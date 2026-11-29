use super::position::{CallRecord, Position, Source};
use super::*;

pub(super) struct Restored {
    pub(super) pc: Pc,
    blocks: Vec<Blocks>,
    returns: Vec<Pc>,
    text_line: Option<u32>,
    position_state: [u8; 2],
    source_line: Option<u32>,
}

impl<'a> Program<'a> {
    fn saved_address(&self, pc: Pc) -> Result<u32, Fault> {
        let script = self
            .scripts
            .get(&pc.script)
            .ok_or(Fault::MissingScript(pc.script))?;
        if let Some(instruction) = script.instructions().get(pc.index) {
            return Ok(script.instruction_address(instruction));
        }
        if pc.index == script.instructions().len() {
            return Ok(end_address(script));
        }
        Err(Fault::Invalid("saved task instruction address"))
    }

    fn saved_pc(&self, script_id: u32, address: u32) -> Result<Pc, Fault> {
        let script = self
            .scripts
            .get(&script_id)
            .ok_or(Fault::MissingScript(script_id))?;
        let index = if address == end_address(script) {
            script.instructions().len()
        } else {
            script
                .index_at_address(address)
                .ok_or(Fault::Invalid("saved task instruction address"))?
        };
        Ok(Pc {
            script: script_id,
            index,
        })
    }

    pub(super) fn save_task(
        &self,
        pc: Pc,
        task: &Task,
        frame: &Frame<'a>,
        callers: &[Frame<'a>],
    ) -> Result<Bytes<'static>, Fault> {
        let script = self
            .scripts
            .get(&pc.script)
            .ok_or(Fault::MissingScript(pc.script))?;
        let version = script.header.version;
        let source = if version == 247 {
            Source::Script(pc.script)
        } else {
            let entry = self
                .script_index
                .and_then(|table| table.scripts.iter().find(|entry| entry.id == pc.script))
                .ok_or(Fault::Invalid("saved task source path"))?;
            Source::Path(c_string(entry.source_path).into())
        };
        let mut position = Position {
            conditions: Vec::new(),
            calls: Vec::new(),
            loops: Vec::new(),
            states: task.position_state,
            line: if saves_source_line(version) {
                task.source_line
            } else {
                task.text_line
            },
            instruction: self.saved_address(pc)?,
            source,
        };
        for (caller, callee) in callers.iter().zip(callers.iter().skip(1).chain([frame])) {
            let returning = callee
                .return_to
                .ok_or(Fault::Invalid("saved task return address"))?;
            caller
                .blocks
                .save(&mut position.conditions, &mut position.loops, |index| {
                    self.saved_address(Pc { index, ..returning })
                })?;
            position.calls.push(CallRecord {
                if_depth: position.conditions.len() as u8,
                loop_depth: position.loops.len() as u8,
                instruction: self.saved_address(returning)?,
                script: returning.script,
            });
        }
        frame
            .blocks
            .save(&mut position.conditions, &mut position.loops, |index| {
                self.saved_address(Pc { index, ..pc })
            })?;
        Ok(Bytes::Owned(position.encode(version)?.into()))
    }

    pub(super) fn restore_task(&self, version: u32, bytes: &[u8]) -> Result<Restored, Fault> {
        let position = Position::parse(version, bytes)?;
        let script = match &position.source {
            Source::Script(script) => *script,
            Source::Path(path) => {
                self.script_index
                    .and_then(|table| {
                        let mut scripts = table.scripts.iter();
                        scripts.find(|entry| {
                            c_string(entry.source_path).eq_ignore_ascii_case(c_string(path))
                        })
                    })
                    .ok_or(Fault::Invalid("saved task source path"))?
                    .id
            }
        };
        let pc = self.saved_pc(script, position.instruction)?;
        let mut blocks = Vec::new();
        let mut returns = Vec::new();
        let (mut if_base, mut loop_base) = (0, 0);
        for (if_end, loop_end, script_id) in position
            .calls
            .iter()
            .map(|call| {
                (
                    usize::from(call.if_depth),
                    usize::from(call.loop_depth),
                    call.script,
                )
            })
            .chain([(position.conditions.len(), position.loops.len(), pc.script)])
        {
            let conditions = position
                .conditions
                .get(if_base..if_end)
                .ok_or(Fault::Invalid("saved call IF depth"))?;
            let loops = position
                .loops
                .get(loop_base..loop_end)
                .ok_or(Fault::Invalid("saved call LOOP depth"))?;
            blocks.push(Blocks::restore(
                conditions,
                loops,
                if_base,
                loop_base,
                |address| Ok(self.saved_pc(script_id, address)?.index),
            )?);
            if_base = if_end;
            loop_base = loop_end;
        }
        for call in &position.calls {
            returns.push(self.saved_pc(call.script, call.instruction)?);
        }
        Ok(Restored {
            pc,
            blocks,
            returns,
            text_line: (!saves_source_line(version)).then_some(position.line),
            position_state: position.states,
            source_line: saves_source_line(version).then_some(position.line),
        })
    }
}

fn saves_source_line(version: u32) -> bool {
    matches!(version, 247 | 290)
}

fn c_string(bytes: &[u8]) -> &[u8] {
    bytes.split(|&byte| byte == 0).next().unwrap_or(bytes)
}

/// The address after the last instruction.
fn end_address(script: &Script) -> u32 {
    if script.header.is_inline() {
        script.header.instruction_bytes
    } else {
        script.instructions().len() as u32
    }
}

impl Restored {
    pub(super) fn apply<'a>(
        self,
        task: &mut Task,
        frame: &mut Frame<'a>,
        callers: &mut Vec<Frame<'a>>,
    ) -> Pc {
        // SCRIPTPOS contains control stacks, not locals or argument registers.
        // Keep existing frame storage at each depth, as the native reader does.
        let old = std::mem::take(callers)
            .into_iter()
            .chain([std::mem::take(frame)]);
        let mut old = old.chain(std::iter::repeat_with(Frame::default));
        let mut frames = Vec::new();
        for (blocks, returning) in self
            .blocks
            .into_iter()
            .zip([None].into_iter().chain(self.returns.into_iter().map(Some)))
        {
            let mut saved = old.next().unwrap();
            saved.blocks = blocks;
            saved.return_to = returning;
            frames.push(saved);
        }
        *frame = frames.pop().unwrap_or_default();
        *callers = frames;
        if let Some(text_line) = self.text_line {
            task.text_line = text_line;
        }
        task.position_state = self.position_state;
        if let Some(source_line) = self.source_line {
            task.source_line = source_line;
        }
        task.text_wait = false;
        self.pc
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::position::{IfRecord, LoopRecord};
    use crate::ybn::ScriptIndexEntry;

    fn commands() -> Commands<'static> {
        Commands {
            reserved: 0,
            commands: vec![Command {
                name: b"END",
                arguments: Vec::new(),
            }],
            trailing: &[],
        }
    }

    fn end_script(version: u32, count: u32, commands: &Commands<'_>) -> Script {
        let mut bytes = b"YSTB".to_vec();
        bytes.extend(version.to_le_bytes());
        if matches!(version, 247 | 290) {
            // Six bytes per inline END: opcode/count followed by source line.
            for word in [count * 6, 0, 32 + count * 6, 0, 0, 0] {
                bytes.extend(word.to_le_bytes());
            }
            for line in 1..=count {
                bytes.extend([0, 0]);
                bytes.extend(line.to_le_bytes());
            }
        } else {
            for word in [count, count * 4, 0, 0, count * 4, 0] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.resize(32 + count as usize * 4, 0);
            for line in 1..=count {
                bytes.extend(line.to_le_bytes());
            }
        }
        Script::read(bytes, commands, Some(0)).unwrap()
    }

    fn entry(id: u32, source_path: &'static [u8]) -> ScriptIndexEntry<'static> {
        ScriptIndexEntry {
            id,
            source_path,
            modified: 0,
            variables: 0,
            labels: 0,
            texts: None,
        }
    }

    fn resident_task() -> Task {
        Task {
            name: Bytes::Borrowed(b"resident"),
            enabled: true,
            active: true,
            priority: 7,
            text_line: 0x8123_4567,
            next_voice: 0xfedc_ba98,
            source_line: 0x0bad_f00d,
            position_state: [10, 11],
            text_wait: true,
        }
    }

    #[test]
    fn restore_preserves_unsaved_metadata_in_all_five_version_routes() {
        // All payloads are hand-written. The saved line is 0x12345678.
        // 247/290 interpret it as source line, while 500/481/555 use TEXTLINE.
        // NEXTVOICE is absent from all native position formats.
        let legacy_247 = [
            b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
            b"aa",
            b"ah",
            b"aa",
            b"aa",
            b"ag",       // empty stacks, state 7/6
            b"bcdefghi", // source line 0x12345678
            b"aaaaaaag", // inline byte PC 6 -> instruction index 1
            b"aaaaaacf", // file number 37 (0x25)
        ]
        .concat();
        let array_290 = [
            b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
            b"aa",
            b"ah",
            b"aa",
            b"aa",
            b"ag",
            b"bcdefghi",
            b"aaaaaaag", // source line, inline byte PC 6
            b"aaaaaaai",
            b"inner.ks", // path length 8
        ]
        .concat();
        let array_500 = [
            b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
            b"aa",
            b"ah",
            b"aa",
            b"aa",
            b"ag",
            b"bcdefghi",
            b"aaaaaaab", // TEXTLINE, split instruction index 1
            b"aaaaaaai",
            b"inner.ks",
        ]
        .concat();
        let modern = [
            b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
            b"aa",
            b"aa",
            b"aa", // no fixed-array state bytes
            b"bcdefghi",
            b"aaaaaaab",
            b"aaaaaaai",
            b"inner.ks",
        ]
        .concat();
        assert_eq!(legacy_247.len(), 42);
        assert_eq!(
            (array_290.len(), array_500.len(), modern.len()),
            (50, 50, 46)
        );
        for (version, wire) in [
            (247, legacy_247.as_slice()),
            (290, array_290.as_slice()),
            (500, array_500.as_slice()),
            (481, modern.as_slice()),
            (555, modern.as_slice()),
        ] {
            let commands = commands();
            let scripts = HashMap::from([(37, end_script(version, 3, &commands))]);
            let labels = Labels {
                buckets: [0; 256],
                labels: Vec::new(),
            };
            let variables = Variables {
                variables: Vec::new(),
            };
            let index = ScriptIndex {
                scripts: vec![entry(37, b"inner.ks")],
            };
            let program = Program {
                scripts: &scripts,
                commands: &commands,
                labels: &labels,
                variables: &variables,
                script_index: Some(&index),
            };
            let mut task = resident_task();
            let mut frame = Frame::default();
            let mut callers = Vec::new();
            let restored = program.restore_task(version, wire).unwrap();
            let pc = restored.apply(&mut task, &mut frame, &mut callers);
            assert_eq!((pc.script, pc.index), (37, 1), "version {version}");
            assert_eq!(task.next_voice, 0xfedc_ba98, "version {version}");
            if matches!(version, 247 | 290) {
                assert_eq!(task.text_line, 0x8123_4567, "version {version}");
                assert_eq!(task.source_line, 0x1234_5678, "version {version}");
            } else {
                assert_eq!(task.text_line, 0x1234_5678, "version {version}");
                assert_eq!(task.source_line, 0x0bad_f00d, "version {version}");
            }
            if matches!(version, 247 | 290 | 500) {
                assert_eq!(task.position_state, [7, 6], "version {version}");
            }
            assert!(!task.text_wait);
            assert!(frame.return_to.is_none());
            assert!(callers.is_empty());
        }
    }

    #[test]
    fn a_saved_path_ends_at_its_first_nul() {
        let commands = commands();
        let scripts = HashMap::from([(37, end_script(481, 3, &commands))]);
        let labels = Labels {
            buckets: [0; 256],
            labels: Vec::new(),
        };
        let variables = Variables {
            variables: Vec::new(),
        };
        let index = ScriptIndex {
            scripts: vec![entry(37, b"inner.ks\0index")],
        };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: Some(&index),
        };
        let wire = b"\x01\x02\x03\x04\x05\x06\x07\x08aaaaaabcdefghiaaaaaaabaaaaaaaninner.KS\0game";
        program.restore_task(481, wire).unwrap();
    }

    #[test]
    fn a_position_after_the_last_instruction_can_be_restored() {
        for version in [247, 290, 500, 481, 555] {
            let commands = commands();
            let scripts = HashMap::from([(37, end_script(version, 3, &commands))]);
            let labels = Labels {
                buckets: [0; 256],
                labels: Vec::new(),
            };
            let variables = Variables {
                variables: Vec::new(),
            };
            let index = ScriptIndex {
                scripts: vec![entry(37, b"inner.ks")],
            };
            let program = Program {
                scripts: &scripts,
                commands: &commands,
                labels: &labels,
                variables: &variables,
                script_index: Some(&index),
            };
            let task = resident_task();
            for last in [2, 3] {
                let pc = Pc {
                    script: 37,
                    index: last,
                };
                let saved = program
                    .save_task(pc, &task, &Frame::default(), &[])
                    .unwrap();
                let restored = program.restore_task(version, saved.get()).unwrap();
                assert_eq!((restored.pc.script, restored.pc.index), (37, last));
                let position = Position::parse(version, saved.get()).unwrap();
                let header = &scripts[&37].header;
                if last == 3 && header.is_inline() {
                    assert_eq!(position.instruction, header.instruction_bytes);
                }
            }
            let pc = Pc {
                script: 37,
                index: 4,
            };
            assert!(
                program
                    .save_task(pc, &task, &Frame::default(), &[])
                    .is_err()
            );
        }
    }

    #[test]
    fn nested_blocks_are_saved_against_the_whole_stack_and_come_back() {
        for version in [247, 290, 500, 481, 555] {
            let commands = commands();
            // The caller's block addresses do not exist in the callee.
            let scripts = HashMap::from([
                (9, end_script(version, 30, &commands)),
                (37, end_script(version, 12, &commands)),
            ]);
            let labels = Labels {
                buckets: [0; 256],
                labels: Vec::new(),
            };
            let variables = Variables {
                variables: Vec::new(),
            };
            let index = ScriptIndex {
                scripts: vec![entry(9, b"outer.ks"), entry(37, b"INNER.ks\0unused")],
            };
            let program = Program {
                scripts: &scripts,
                commands: &commands,
                labels: &labels,
                variables: &variables,
                script_index: Some(&index),
            };
            let mut outer = Frame::default();
            outer.blocks.enter_loop(20, 28, 3).unwrap();
            outer.blocks.enter_if(21, 26).unwrap();
            let mut inner = Frame {
                return_to: Some(Pc {
                    script: 9,
                    index: 24,
                }),
                ..Frame::default()
            };
            inner.blocks.enter_if(1, 10).unwrap();
            inner.blocks.enter_loop(2, 8, 5).unwrap();
            inner.blocks.next_iteration(8).unwrap();
            inner.blocks.enter_if(3, 7).unwrap();
            let pc = Pc {
                script: 37,
                index: 5,
            };
            let mut task = resident_task();
            let mut callers = vec![outer];
            let saved = program.save_task(pc, &task, &inner, &callers).unwrap();
            let unit = if matches!(version, 247 | 290) { 6 } else { 1 };
            let branch = |state, start: u32, end: u32| IfRecord {
                state,
                start: start * unit,
                end: end * unit,
            };
            let running = |state, start: u32, end: u32, count, iteration| LoopRecord {
                state,
                start: start * unit,
                end: end * unit,
                count,
                iteration,
            };
            let mut position = Position {
                conditions: vec![branch(1, 21, 26), branch(1, 1, 10), branch(2, 3, 7)],
                calls: vec![CallRecord {
                    if_depth: 1,
                    loop_depth: 1,
                    instruction: 24 * unit,
                    script: 9,
                }],
                loops: vec![running(0, 21, 28, 3, 1), running(2, 3, 8, 5, 2)],
                states: match version {
                    247 | 290 | 500 => [10, 11],
                    _ => [0, 0],
                },
                line: match version {
                    247 | 290 => 0x0bad_f00d,
                    _ => 0x8123_4567,
                },
                instruction: 5 * unit,
                source: if version == 247 {
                    Source::Script(37)
                } else {
                    Source::Path(b"INNER.ks".to_vec())
                },
            };
            let parsed = Position::parse(version, saved.get()).unwrap();
            assert_eq!(parsed, position, "{version}");

            if let Source::Path(path) = &mut position.source {
                *path = b"inner.KS".to_vec();
            }
            let wire = position.encode(version).unwrap();
            let restored = program.restore_task(version, &wire).unwrap();
            let mut frame = Frame::default();
            let pc = restored.apply(&mut task, &mut frame, &mut callers);
            let again = program.save_task(pc, &task, &frame, &callers).unwrap();
            assert_eq!(again.get(), saved.get(), "{version}");

            // An IF that ends where it starts, and a LOOP that does.
            let mut invalid = position.clone();
            invalid.conditions[2].end = invalid.conditions[2].start;
            let wire = invalid.encode(version).unwrap();
            assert!(program.restore_task(version, &wire).is_err(), "{version}");
            let mut invalid = position.clone();
            invalid.loops[1].end = 2 * unit;
            let wire = invalid.encode(version).unwrap();
            assert!(program.restore_task(version, &wire).is_err(), "{version}");
        }
    }

    #[test]
    fn restore_resolves_each_return_address_in_the_recorded_caller_script() {
        // Caller 9 has instructions 0..3; callee 37 only has 0..1.
        // PC 3 is valid only in caller 9, never in the current callee.
        let wire = [
            b"\x01\x02\x03\x04\x05\x06\x07\x08".as_slice(),
            b"aa", // IF count 0
            b"ab", // one native call record
            b"aa",
            b"aa",       // caller IF/LOOP depth 0
            b"aaaaaaad", // return instruction 3
            b"aaaaaaaj", // caller script 9
            b"aa",       // LOOP count 0
            b"bcdefghi", // TEXTLINE 0x12345678
            b"aaaaaaab", // current instruction 1 in callee 37
            b"aaaaaaai",
            b"inner.ks",
        ]
        .concat();
        assert_eq!(wire.len(), 66);
        let commands = commands();
        let scripts = HashMap::from([
            (9, end_script(481, 4, &commands)),
            (37, end_script(481, 2, &commands)),
        ]);
        let labels = Labels {
            buckets: [0; 256],
            labels: Vec::new(),
        };
        let variables = Variables {
            variables: Vec::new(),
        };
        let index = ScriptIndex {
            scripts: vec![entry(9, b"outer.ks"), entry(37, b"inner.ks")],
        };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: Some(&index),
        };
        let restored = program.restore_task(481, &wire).unwrap();
        assert_eq!((restored.pc.script, restored.pc.index), (37, 1));
        assert_eq!(restored.returns.len(), 1);
        assert_eq!(
            (restored.returns[0].script, restored.returns[0].index),
            (9, 3)
        );
        let mut task = resident_task();
        let mut frame = Frame::default();
        let mut callers = Vec::new();
        let pc = restored.apply(&mut task, &mut frame, &mut callers);
        assert_eq!((pc.script, pc.index), (37, 1));
        assert_eq!(callers.len(), 1);
        assert!(callers[0].return_to.is_none());
        let returning = frame.return_to.unwrap();
        assert_eq!((returning.script, returning.index), (9, 3));
    }
}

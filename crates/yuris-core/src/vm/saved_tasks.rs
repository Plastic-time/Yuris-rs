use super::position::{CallRecord, ErogePosition, EuphoriaPosition, FourLeafPosition, Position};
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
            return Ok(if script.header.is_inline() {
                script.header.instruction_bytes
            } else {
                pc.index as u32
            });
        }
        Err(Fault::Invalid("saved task instruction address"))
    }

    fn saved_pc(&self, script_id: u32, address: u32) -> Result<Pc, Fault> {
        let script = self
            .scripts
            .get(&script_id)
            .ok_or(Fault::MissingScript(script_id))?;
        let index = script
            .index_at_address(address)
            .ok_or(Fault::Invalid("saved task instruction address"))?;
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
        let mut position = Position {
            text_line: task.text_line,
            instruction: self.saved_address(pc)?,
            ..Position::default()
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
        let script = self
            .scripts
            .get(&pc.script)
            .ok_or(Fault::MissingScript(pc.script))?;
        let version = script.header.version;
        let source_line = task.source_line;
        if version == 247 {
            return Ok(Bytes::Owned(
                FourLeafPosition {
                    conditions: position.conditions,
                    native_a4: task.position_state[0],
                    calls: position.calls,
                    loops: position.loops,
                    native_2c0: task.position_state[1],
                    source_line,
                    instruction: position.instruction,
                    script: pc.script,
                }
                .encode()?
                .into(),
            ));
        }
        let path = self
            .script_index
            .and_then(|table| table.scripts.iter().find(|entry| entry.id == pc.script))
            .ok_or(Fault::Invalid("saved task source path"))?
            .source_path;
        position
            .script_path
            .extend_from_slice(path.split(|&byte| byte == 0).next().unwrap_or_default());
        let bytes = match version {
            290 => ErogePosition {
                conditions: position.conditions,
                call_state: task.position_state[0],
                calls: position.calls,
                loops: position.loops,
                local_state: task.position_state[1],
                line: source_line,
                instruction: position.instruction,
                script_path: position.script_path,
            }
            .encode()?,
            500 => EuphoriaPosition {
                conditions: position.conditions,
                call_state: task.position_state[0],
                calls: position.calls,
                loops: position.loops,
                local_state: task.position_state[1],
                line: task.text_line,
                instruction: position.instruction,
                script_path: position.script_path,
            }
            .encode()?,
            _ => position.encode()?,
        };
        Ok(Bytes::Owned(bytes.into()))
    }

    pub(super) fn restore_task(&self, version: u32, bytes: &[u8]) -> Result<Restored, Fault> {
        let mut position_state = [0; 2];
        let mut direct_script = None;
        let mut source_line = None;
        let position = match version {
            247 => {
                let (saved, _) = FourLeafPosition::parse(bytes)?;
                position_state = [saved.native_a4, saved.native_2c0];
                direct_script = Some(saved.script);
                source_line = Some(saved.source_line);
                Position {
                    conditions: saved.conditions,
                    calls: saved.calls,
                    loops: saved.loops,
                    instruction: saved.instruction,
                    ..Position::default()
                }
            }
            290 => {
                let (saved, _) = ErogePosition::parse(bytes)?;
                position_state = [saved.call_state, saved.local_state];
                source_line = Some(saved.line);
                Position {
                    conditions: saved.conditions,
                    calls: saved.calls,
                    loops: saved.loops,
                    instruction: saved.instruction,
                    script_path: saved.script_path,
                    ..Position::default()
                }
            }
            500 => {
                let (saved, _) = EuphoriaPosition::parse(bytes)?;
                position_state = [saved.call_state, saved.local_state];
                Position {
                    conditions: saved.conditions,
                    calls: saved.calls,
                    loops: saved.loops,
                    instruction: saved.instruction,
                    script_path: saved.script_path,
                    text_line: saved.line,
                }
            }
            _ => Position::parse(bytes)?.0,
        };
        let script = if let Some(script) = direct_script {
            script
        } else {
            self.script_index
                .and_then(|table| {
                    table.scripts.iter().find(|entry| {
                        entry
                            .source_path
                            .eq_ignore_ascii_case(&position.script_path)
                    })
                })
                .ok_or(Fault::Invalid("saved task source path"))?
                .id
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
            text_line: (!matches!(version, 247 | 290)).then_some(position.text_line),
            position_state,
            source_line,
        })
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

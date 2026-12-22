use crate::ybn::{Expression, RegisterLayout, Token, VariableForm};

use super::calls::Parameters;
use super::value::{Bytes, Place, Selection, Value};
use super::{Fault, Frame, Host, LayerOperation, Pc, Program, Site};

pub(super) struct Interaction<'a> {
    title: Option<Menu>,
    title_reset: Option<Pc>,
    title_ready: bool,
    title_opened: bool,
    title_button: Option<u16>,
    story: Option<Menu>,
    options: Vec<(usize, Bytes<'a>)>,
    options_ready: bool,
    narration: Option<Pc>,
    dialogue_click: Option<(Pc, Pc)>,
    button_waits: [Option<Pc>; 4],
    text_click: Option<(Pc, Pc)>,
    text_click_pending: bool,
    movie_click: Option<Menu>,
    legacy_setup: Option<Pc>,
    legacy_flags: LegacyFlags,
    graphical_setup: Option<Pc>,
    graphical_pending: bool,
    mouse_option: Option<usize>,
    answers: usize,
}

/// Where a legacy text menu keeps its per-option disable flags.
enum LegacyFlags {
    /// The bundle has no `es.SEL.A`: every option is enabled.
    Absent,
    /// `es.SEL.A` assigns this script-local `@` array at the loop index.
    Array(u32, u16),
    /// `es.SEL.A` exists but its flag assignment has another shape.
    Unrecognised,
}

struct Menu {
    entry: Pc,
    wait: Option<Pc>,
    callback: Pc,
}

pub(super) enum Input {
    None,
    Stop,
    Click(Pc, usize),
    Button(Pc, u16),
}

pub(super) struct Advance<'a> {
    pub(super) callback: Pc,
    pub(super) arguments: Parameters<'a>,
    pub(super) pending_presentation: bool,
}

impl<'a> Interaction<'a> {
    pub(super) fn new(program: &Program<'a>, layout: RegisterLayout) -> Self {
        let find = |name: &[u8]| program.label_pc(program.label(name).ok()?).ok();
        let wait = |entry: Pc| {
            let script = program.scripts.get(&entry.script)?;
            let instructions = &script.instructions()[entry.index..];
            let mut wait = None;
            for (index, pair) in instructions.windows(2).enumerate() {
                let name = program.commands.get(pair[0].opcode)?.name;
                if name == b"RETURN" {
                    break;
                }
                if name == b"WAIT" && program.commands.get(pair[1].opcode)?.name == b"LOOPEND" {
                    wait = Some(Pc {
                        script: entry.script,
                        index: entry.index + index,
                    });
                }
            }
            wait
        };
        let mut title_button = None;
        let title = if let (Some(entry), Some(callback)) =
            (find(b"ES.TITLE.LOOP"), find(b"ES.TITLE.BTN.START.ON"))
        {
            Some(Menu {
                entry,
                wait: None,
                callback,
            })
        } else if let (Some(entry), Some(callback)) =
            (find(b"es.SceneTitle"), find(b"es.SceneTitle.Start"))
        {
            let button = find(b"es.SceneTitle.DOWN")
                .and_then(|pc| first_button(program, pc).map(|slot| (pc, slot)));
            let callback = match button {
                Some((pc, slot)) => {
                    title_button = slot;
                    pc
                }
                None => callback,
            };
            Some(Menu {
                entry,
                wait: wait(entry),
                callback,
            })
        } else {
            None
        };
        let story = find(b"ES.SEL.SET")
            .zip(find(b"ES.SEL.BTN.SEL.ON"))
            .map(|(entry, callback)| Menu {
                entry,
                wait: wait(entry),
                callback,
            });
        let legacy_setup = if story.is_none() {
            find(b"ES.SEL.SET")
        } else {
            None
        };
        let advance =
            find(b"ES.GAMEMAIN.TIP.CLICK.LEAVE.ONCE").or_else(|| find(b"ES.GAMEMAIN.TIP.CLICK.ON"));
        Self {
            title,
            title_reset: find(b"ES.TITLE.INIT").or_else(|| find(b"SCENARIO_TITLE")),
            title_ready: false,
            title_opened: false,
            title_button,
            story,
            options: Vec::new(),
            options_ready: false,
            narration: layout.file_text.and_then(|_| find(b"es.ScenarioAddText")),
            dialogue_click: find(b"es.WA.SET").zip(advance),
            button_waits: [
                b"es.TX.CLICK".as_slice(),
                b"es.ScriptWait",
                b"es.CLICKWAIT",
                b"es.MoviePlay",
            ]
            .map(|name| find(name).and_then(wait)),
            text_click: find(b"es.TX.CLICK.PRE").zip(advance),
            text_click_pending: false,
            movie_click: find(b"ES.CSEL.SET").zip(find(b"ES.CSEL.BTN.SEL.ON")).map(
                |(entry, callback)| Menu {
                    entry,
                    callback,
                    wait: wait(entry),
                },
            ),
            legacy_setup,
            legacy_flags: match legacy_setup.and_then(|_| find(b"es.SEL.A")) {
                None => LegacyFlags::Absent,
                Some(pc) => legacy_flag_array(program, pc, layout.loop_counter)
                    .map_or(LegacyFlags::Unrecognised, |(script, slot)| {
                        LegacyFlags::Array(script, slot)
                    }),
            },
            graphical_setup: find(b"es.SEL4.SET"),
            graphical_pending: false,
            mouse_option: None,
            answers: 0,
        }
    }

    /// The input hooks this bundle lacks, named in the watchdog error so a
    /// title whose E-ris labels differ is not mistaken for a slow script.
    pub(super) fn unrecognised(&self) -> String {
        let click = self.button_waits.iter().any(Option::is_some)
            || self.dialogue_click.is_some()
            || self.text_click.is_some();
        let missing: Vec<_> = [
            (self.title.is_none(), "title menu"),
            (
                self.story.is_none() && self.legacy_setup.is_none(),
                "story choice",
            ),
            (!click, "click wait"),
        ]
        .into_iter()
        .filter_map(|(missing, name)| missing.then_some(name))
        .collect();
        match missing.split_last() {
            None => String::new(),
            Some((last, [])) => format!("{last} labels"),
            Some((last, rest)) => format!("{} or {last} labels", rest.join(", ")),
        }
    }

    /// How many choices the host has answered, for the progress watchdog.
    pub(super) fn answers(&self) -> usize {
        self.answers
    }

    pub(super) fn requests_button(&self, pc: Pc) -> bool {
        self.button_waits.contains(&Some(pc))
    }

    pub(super) fn has_scripted_text_click(&self) -> bool {
        self.dialogue_click.is_some()
            || self.text_click.is_some()
            || self.button_waits[..3].iter().any(Option::is_some)
    }

    pub(super) fn requests_movie_button(&self, pc: Pc) -> bool {
        self.button_waits[3] == Some(pc)
    }

    pub(super) fn visit(&mut self, destination: Pc) {
        if self.title_reset == Some(destination) {
            self.title_ready = false;
            self.title_opened = false;
        }
    }

    pub(super) fn entered(
        &mut self,
        destination: Pc,
        registers: RegisterLayout,
        parameters: &Parameters<'a>,
    ) -> Result<(), Fault> {
        if self.graphical_setup == Some(destination) {
            self.graphical_pending = true;
            self.options.clear();
            self.mouse_option = None;
        }
        if self
            .story
            .as_ref()
            .is_some_and(|menu| menu.entry == destination)
            || self.legacy_setup == Some(destination)
        {
            self.options.clear();
            self.options_ready = false;
            self.mouse_option = None;
            for index in 1..=registers.slots {
                let text = string_parameter(registers, parameters, index)?;
                if text.get().is_empty() {
                    break;
                }
                self.options.try_reserve(1).map_err(Fault::Allocation)?;
                self.options.push((index, text));
            }
        }
        Ok(())
    }

    pub(super) fn returned(&mut self, frame: &Frame<'a>) {
        if let Some(entry) = frame.entry {
            if self
                .title
                .as_ref()
                .is_some_and(|menu| menu.entry == entry && menu.wait.is_none())
            {
                self.title_ready = true;
            }
            if self
                .story
                .as_ref()
                .is_some_and(|menu| menu.entry == entry && menu.wait.is_none())
            {
                self.options_ready = true;
            }
            if self.text_click.is_some_and(|(ready, _)| entry == ready) {
                self.text_click_pending = true;
            }
        }
    }

    pub(super) fn narrative(
        &self,
        frame: &Frame<'a>,
        layout: RegisterLayout,
    ) -> Result<Option<Bytes<'a>>, Fault> {
        if self.narration.is_some() && frame.entry == self.narration {
            let text = string_parameter(layout, &frame.parameters, 1)?;
            return Ok((!text.get().is_empty()).then_some(text));
        }
        Ok(None)
    }

    pub(super) fn mouse(
        &mut self,
        site: Site,
        layer: &[u8],
        number: i64,
        accept_input: bool,
        host: &mut impl Host,
        read: impl Fn(u32, &Place) -> Result<Value<'a>, Fault>,
    ) -> Result<Option<bool>, Fault> {
        if !accept_input {
            return Ok(Some(false));
        }
        let graphical = self.graphical_pending && layer.eq_ignore_ascii_case(b"SEL4.BTN.OFF");
        let text = self.legacy_setup.is_some() && layer.eq_ignore_ascii_case(b"SEL.CG");
        if !graphical && !text {
            return Ok(Some(false));
        }
        if graphical && self.options.is_empty() {
            // The legacy graphical selector checks layer instances 1 through
            // 11. Only the buttons the script created belong in the menu.
            for number in 1..=11 {
                let exists = host
                    .layer(layer, number, LayerOperation::Query(b"EXIST"))
                    .map_err(Fault::Host)?;
                if exists.is_some_and(|exists| exists > 0) {
                    self.options.try_reserve(1).map_err(Fault::Allocation)?;
                    let caption = Bytes::owned(format!("Button {number}").into_bytes())?;
                    self.options.push((number as usize, caption));
                }
            }
        }
        if !self.options.is_empty() && self.mouse_option.is_none() {
            if text && matches!(self.legacy_flags, LegacyFlags::Unrecognised) {
                return Err(Fault::Unsupported(
                    "es.SEL.A enable flags in an unrecognised form",
                ));
            }
            let mut enabled = Vec::new();
            for (index, caption) in &self.options {
                if text && let LegacyFlags::Array(script, slot) = self.legacy_flags {
                    let place = Place {
                        slot,
                        prefix: b'@',
                        selection: Selection::Cell([*index as i64].into()),
                    };
                    if read(script, &place)?.int()? != 0 {
                        continue;
                    }
                }
                enabled.push((*index, caption.get()));
            }
            if enabled.is_empty() {
                return Ok(Some(false));
            }
            let captions: Vec<_> = enabled.iter().map(|(_, text)| *text).collect();
            let Some(option) = host.choose(site, &captions).map_err(Fault::Host)? else {
                return Ok(None);
            };
            self.answers += 1;
            if !(1..=enabled.len()).contains(&option) {
                return Err(Fault::Invalid("choice index"));
            }
            self.mouse_option = Some(enabled[option - 1].0);
        }
        let hit = usize::try_from(number)
            .ok()
            .is_some_and(|number| self.mouse_option == Some(number));
        if hit {
            self.options.clear();
            self.mouse_option = None;
            self.graphical_pending = false;
        }
        Ok(Some(hit))
    }

    pub(super) fn input(
        &mut self,
        pc: Pc,
        frame: &mut Frame<'a>,
        clock_ms: i64,
        site: Site,
        host: &mut impl Host,
    ) -> Result<Input, Fault> {
        if let Some(title) = &self.title
            && ((!self.title_opened && self.title_ready)
                || (!frame.clicked && title.wait == Some(pc)))
        {
            if !host.title_input_ready(clock_ms).map_err(Fault::Host)? {
                return Ok(Input::None);
            }
            self.title_opened = true;
            frame.clicked = true;
            let action = answer(
                &mut self.answers,
                host.title_menu(site).map_err(Fault::Host)?,
                1,
                title.callback,
            )?;
            return Ok(match (action, self.title_button) {
                (Input::Click(pc, _), Some(slot)) => Input::Button(pc, slot),
                (action, _) => action,
            });
        }
        if let Some(story) = &self.story
            && !self.options.is_empty()
            && (self.options_ready || story.wait == Some(pc))
        {
            let options: Vec<_> = self.options.iter().map(|(_, text)| text.get()).collect();
            let action = choose(&mut self.answers, host, site, &options, story.callback)?;
            self.options.clear();
            self.options_ready = false;
            return Ok(action);
        }
        Ok(Input::None)
    }

    pub(super) fn advance(
        &mut self,
        frame: &mut Frame<'a>,
        pc: Pc,
        layout: RegisterLayout,
    ) -> Result<Option<Advance<'a>>, Fault> {
        if self.text_click_pending
            && let Some((_, click)) = self.text_click
        {
            self.text_click_pending = false;
            return Ok(Some(Advance {
                callback: click,
                arguments: Parameters::default(),
                pending_presentation: true,
            }));
        }
        if frame.clicked {
            return Ok(None);
        }
        if let Some((wait, click)) = self.dialogue_click
            && frame.entry == Some(wait)
        {
            frame.clicked = true;
            return Ok(Some(Advance {
                callback: click,
                arguments: Parameters::default(),
                pending_presentation: false,
            }));
        }
        if let Some(menu) = &self.movie_click
            && menu.wait == Some(pc)
            && frame.entry == Some(menu.entry)
        {
            let place = Place {
                slot: layout.parameters,
                prefix: b'@',
                selection: Selection::Cell([1].into()),
            };
            // Both cut-in modes finish through this callback with PINT=1.
            // Mode 2 does so after 61 gesture reversals. Only a set PINT2
            // time limit sends PINT=0, and no sample sets one.
            if matches!(frame.parameters.get(0, &place, layout.slots)?.int()?, 1 | 2) {
                let mut parameters = Parameters::default();
                parameters.put(
                    b"PINT",
                    b"P",
                    layout,
                    crate::vm::value::NumericRules::Legacy,
                    Value::Integer(1),
                )?;
                frame.clicked = true;
                return Ok(Some(Advance {
                    callback: menu.callback,
                    arguments: parameters,
                    pending_presentation: false,
                }));
            }
        }
        Ok(None)
    }
}

// The legacy setter assigns each disable flag at the current loop index.
// Read that array at the hit test because the script also resets its cells.
fn legacy_flag_array(program: &Program<'_>, entry: Pc, loop_counter: u16) -> Option<(u32, u16)> {
    let script = program.scripts.get(&entry.script)?;
    for instruction in &script.instructions()[entry.index..] {
        match program.commands.get(instruction.opcode)?.name {
            b"RETURN" => return None,
            b"LET" => {
                let arg = script.arguments(instruction).first()?;
                let mut dest = Expression::new(script.argument_bytes(arg)?);
                if let Some(Ok(Token::Variable {
                    form: VariableForm::IndexBase,
                    prefix: b'@',
                    slot,
                })) = dest.next()
                    && matches!(dest.next(), Some(Ok(Token::Variable {
                        form: VariableForm::Scalar, prefix: b'@', slot
                    })) if slot == loop_counter)
                    && matches!(dest.next(), Some(Ok(Token::Operator("index"))))
                    && dest.next().is_none()
                {
                    return Some((entry.script, slot));
                }
            }
            _ => {}
        }
    }
    None
}

fn first_button(program: &Program<'_>, callback: Pc) -> Option<Option<u16>> {
    let script = program.scripts.get(&callback.script)?;
    let first_test = script.instructions().get(callback.index + 1)?;
    let command = program.commands.get(first_test.opcode)?.name;
    let arguments = script.arguments(first_test);
    let arg = match command {
        b"IF" => arguments.first()?,
        b"LET" => arguments.get(1)?,
        _ => return None,
    };
    let mut expression = Expression::new(script.argument_bytes(arg)?);
    if !matches!(
        expression.next(),
        Some(Ok(Token::Variable {
            form: VariableForm::Scalar,
            ..
        }))
    ) {
        return None;
    }
    let slot = match expression.next()? {
        Ok(Token::Integer(1)) => None,
        Ok(Token::Variable {
            form: VariableForm::Scalar,
            slot,
            prefix: b'@',
        }) => Some(slot),
        _ => return None,
    };
    if !matches!(expression.next(), Some(Ok(Token::Operator("==")))) || expression.next().is_some()
    {
        return None;
    }
    Some(slot)
}

fn string_parameter<'a>(
    registers: RegisterLayout,
    parameters: &Parameters<'a>,
    index: usize,
) -> Result<Bytes<'a>, Fault> {
    let slot = registers.parameters + 2;
    let place = Place {
        slot,
        prefix: b'$',
        selection: Selection::Cell([index as i64].into()),
    };
    let value = parameters.get(2, &place, registers.slots)?;
    match value {
        Value::String(bytes) => Ok(bytes),
        _ => Err(Fault::Invalid("string parameter register")),
    }
}

fn choose(
    answers: &mut usize,
    host: &mut impl Host,
    site: Site,
    items: &[&[u8]],
    target: Pc,
) -> Result<Input, Fault> {
    answer(
        answers,
        host.choose(site, items).map_err(Fault::Host)?,
        items.len(),
        target,
    )
}

fn answer(
    answers: &mut usize,
    response: Option<usize>,
    count: usize,
    target: Pc,
) -> Result<Input, Fault> {
    match response {
        Some(answer) if (1..=count).contains(&answer) => {
            *answers += 1;
            Ok(Input::Click(target, answer))
        }
        Some(_) => Err(Fault::Invalid("choice index")),
        None => Ok(Input::Stop),
    }
}

#[cfg(test)]
mod capture_tests {
    use super::*;
    use crate::ybn::{Commands, Labels, Variables};
    use std::collections::HashMap;
    use std::io;

    #[test]
    fn pending_capture_does_not_request_a_synthetic_mouse_choice() {
        struct Choose(usize);
        impl Host for Choose {
            fn word(&mut self, _: Site, _: &[u8]) -> io::Result<()> {
                Ok(())
            }
            fn choose(&mut self, _: Site, _: &[&[u8]]) -> io::Result<Option<usize>> {
                self.0 += 1;
                Ok(Some(1))
            }
        }
        let scripts = HashMap::new();
        let commands = Commands {
            reserved: 0,
            commands: Vec::new(),
            trailing: &[],
        };
        let labels = Labels {
            buckets: [0; 256],
            labels: Vec::new(),
        };
        let variables = Variables {
            variables: Vec::new(),
        };
        let program = Program {
            scripts: &scripts,
            commands: &commands,
            labels: &labels,
            variables: &variables,
            script_index: None,
        };
        for accept_input in [false, true] {
            let mut interaction = Interaction::new(&program, super::super::registers(290).unwrap());
            interaction.graphical_pending = true;
            interaction.options.push((1, Bytes::Borrowed(b"option")));
            let mut host = Choose(0);
            let hit = interaction
                .mouse(
                    Site {
                        script: 1,
                        offset: 32,
                        line: 1,
                        opcode: 0,
                    },
                    b"SEL4.BTN.OFF",
                    1,
                    accept_input,
                    &mut host,
                    |_, _| Ok(Value::Integer(0)),
                )
                .unwrap();
            assert_eq!(
                (hit, host.0),
                (Some(accept_input), usize::from(accept_input))
            );
        }
    }
}

use super::VisualCommand;

/// Settings shared by WORD production and the native text-window consumer.
pub struct NativeTextState {
    output_mode: i8,
    auto_return: i32,
    auto_page: i32,
    auto_click: i32,
    click_buttons: [u32; 4],
    skip_buttons: [u32; 4],
}

/// TEXT appends its controls before clearing the stream, when requested.
#[derive(Default)]
pub struct NativeTextActions {
    flags: [u8; 5],
    count: usize,
    pub clear: bool,
    pub suspend: bool,
}

impl NativeTextActions {
    pub fn controls(&self) -> &[u8] {
        &self.flags[..self.count]
    }

    fn push(&mut self, flag: u8) {
        self.flags[self.count] = flag;
        self.count += 1;
    }
}

impl NativeTextState {
    /// Defaults observed in the native text-object initializers. Version
    /// 555 removed the built-in window and keeps only script text buffers.
    pub fn for_version(version: u32) -> Option<Self> {
        let mut state = match version {
            247 | 290 | 481 | 500 => Self::new(1, 1, 1, 1),
            555 => Self::new(0, 0, 0, 0),
            _ => return None,
        };
        if version != 555 {
            state.click_buttons = [1, 13, 0x3ff, 0x3ff];
            state.skip_buttons = [17, 0x3ff, 0x3ff, 0x3ff];
        }
        Some(state)
    }

    /// The caller supplies defaults proven for the selected engine layout.
    pub fn new(output_mode: i8, auto_return: i32, auto_page: i32, auto_click: i32) -> Self {
        Self {
            output_mode,
            auto_return,
            auto_page,
            auto_click,
            click_buttons: [0x3ff; 4],
            skip_buttons: [0x3ff; 4],
        }
    }

    pub fn output_mode(&self) -> i8 {
        self.output_mode
    }

    pub fn automatic(&self) -> (i32, i32, i32) {
        (self.auto_return, self.auto_page, self.auto_click)
    }

    /// Indices into the engine's 1024-entry key-counter table.
    pub fn button_slots(&self) -> ([u32; 4], [u32; 4]) {
        (self.click_buttons, self.skip_buttons)
    }

    pub fn apply(&mut self, command: &VisualCommand<'_>) -> NativeTextActions {
        self.apply_ordered(command, true)
    }

    /// The 247 handler appends RETURN/PAGE before it handles CLICK.
    pub fn apply_247(&mut self, command: &VisualCommand<'_>) -> NativeTextActions {
        self.apply_ordered(command, false)
    }

    fn apply_ordered(
        &mut self,
        command: &VisualCommand<'_>,
        click_first: bool,
    ) -> NativeTextActions {
        let integer = |name| command.operand(name).and_then(|operand| operand.integer());
        if let Some(mode) = integer(b"OUTPUTMODE") {
            self.output_mode = mode as i8;
        }
        for (names, slots) in [
            (
                [
                    b"CLICKBUTTON".as_slice(),
                    b"CLICKBUTTON2",
                    b"CLICKBUTTON3",
                    b"CLICKBUTTON4",
                ],
                &mut self.click_buttons,
            ),
            (
                [
                    b"SKIPBUTTON".as_slice(),
                    b"SKIPBUTTON2",
                    b"SKIPBUTTON3",
                    b"SKIPBUTTON4",
                ],
                &mut self.skip_buttons,
            ),
        ] {
            for (name, slot) in names.into_iter().zip(slots.iter_mut()) {
                if let Some(value) = integer(name) {
                    let value = value as u32;
                    *slot = if value == 0 { 0x3ff } else { value };
                }
            }
        }
        let mut actions = NativeTextActions::default();
        if !click_first {
            for (name, flag) in [(b"RETURN".as_slice(), b'R'), (b"PAGE".as_slice(), b'P')] {
                if integer(name) == Some(1) {
                    actions.push(flag);
                }
            }
        }
        if integer(b"CLICK") == Some(1) {
            actions.push(b'C');
            if self.output_mode != 0 {
                actions.suspend = true;
                return actions;
            }
        }
        for (name, flag) in [
            (b"RETURN".as_slice(), b'R'),
            (b"PAGE".as_slice(), b'P'),
            (b"CLICKRETURN".as_slice(), b'r'),
            (b"CLICKPAGE".as_slice(), b'p'),
        ] {
            if !click_first && matches!(flag, b'R' | b'P') {
                continue;
            }
            if integer(name) == Some(1) {
                actions.push(flag);
            }
        }
        actions.clear = integer(b"CLEAR") == Some(1);
        for (name, target) in [
            (b"AUTORETURN".as_slice(), &mut self.auto_return),
            (b"AUTOPAGE".as_slice(), &mut self.auto_page),
            (b"AUTOCLICK".as_slice(), &mut self.auto_click),
        ] {
            if let Some(value) = integer(name) {
                *target = value as i32;
            }
        }
        actions
    }

    /// RETURNCODE adds these controls before its final E flag.
    pub fn returncode(&self) -> NativeTextActions {
        let mut actions = NativeTextActions::default();
        if self.output_mode != 0 {
            for (enabled, flag) in [
                (self.auto_click, b'C'),
                (self.auto_return, b'R'),
                (self.auto_page, b'P'),
            ] {
                if enabled != 0 {
                    actions.push(flag);
                }
            }
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::{VisualOperand, VisualResult};

    fn text(items: &[(&'static [u8], i64)]) -> VisualCommand<'static> {
        VisualCommand {
            name: b"TEXT",
            operands: items
                .iter()
                .map(|&(name, value)| VisualOperand::new(name, VisualResult::Integer(value)))
                .collect(),
        }
    }

    #[test]
    fn click_precedes_other_controls_and_skips_later_settings_in_native_mode() {
        let mut state = NativeTextState::new(0, 3, 5, 7);
        let actions = state.apply(&text(&[
            (b"OUTPUTMODE", 0x101),
            (b"RETURN", 1),
            (b"CLEAR", 1),
            (b"AUTOCLICK", 0),
            (b"CLICK", 1),
        ]));
        assert_eq!(state.output_mode(), 1);
        assert_eq!(actions.controls(), b"C");
        assert!(actions.suspend);
        assert!(!actions.clear);
        assert_eq!(state.automatic(), (3, 5, 7));
    }

    #[test]
    fn script_mode_continues_controls_in_native_order_and_then_clears() {
        let mut state = NativeTextState::new(1, 1, 1, 1);
        let actions = state.apply(&text(&[
            (b"CLICKPAGE", 1),
            (b"PAGE", 1),
            (b"OUTPUTMODE", 256),
            (b"CLEAR", 1),
            (b"CLICKRETURN", 1),
            (b"RETURN", 1),
            (b"CLICK", 1),
            (b"AUTORETURN", 3),
        ]));
        assert_eq!(actions.controls(), b"CRPrp");
        assert!(actions.clear);
        assert!(!actions.suspend);
        assert_eq!(state.output_mode(), 0);
        assert_eq!(state.automatic(), (3, 1, 1));
    }

    #[test]
    fn legacy_247_appends_return_and_page_before_click_can_suspend() {
        let mut state = NativeTextState::new(1, 3, 5, 7);
        let actions = state.apply_247(&text(&[
            (b"CLICKRETURN", 1),
            (b"PAGE", 1),
            (b"RETURN", 1),
            (b"CLICK", 1),
        ]));
        assert_eq!(actions.controls(), b"RPC");
        assert!(actions.suspend);
        let mut state = NativeTextState::new(0, 3, 5, 7);
        let actions = state.apply_247(&text(&[
            (b"CLICKPAGE", 1),
            (b"CLICKRETURN", 1),
            (b"PAGE", 1),
            (b"RETURN", 1),
            (b"CLICK", 1),
        ]));
        assert_eq!(actions.controls(), b"RPCrp");
        assert!(!actions.suspend);
    }

    #[test]
    fn controls_compare_the_full_integer_while_settings_store_low_bits() {
        let mut state = NativeTextState::new(0, 1, 1, 1);
        let actions = state.apply(&text(&[
            (b"RETURN", 0x1_0000_0001),
            (b"CLEAR", 2),
            (b"CLICK", -1),
            (b"OUTPUTMODE", 255),
            (b"AUTORETURN", 0x1_0000_0000),
            (b"AUTOPAGE", -3),
        ]));
        assert!(actions.controls().is_empty());
        assert!(!actions.clear);
        assert!(!actions.suspend);
        assert_eq!(state.output_mode(), -1);
        assert_eq!(state.automatic(), (0, -3, 1));
        assert_eq!(state.returncode().controls(), b"CP");
    }

    #[test]
    fn returncode_appends_click_return_page_for_every_nonzero_mode() {
        for mode in [1, 2, -1] {
            let state = NativeTextState::new(mode, 3, -5, 7);
            assert_eq!(state.returncode().controls(), b"CRP");
        }
        let state = NativeTextState::new(0, 3, -5, 7);
        assert!(state.returncode().controls().is_empty());
        let state = NativeTextState::new(1, 0, 0, 0);
        assert!(state.returncode().controls().is_empty());
    }

    #[test]
    fn defaults_follow_the_observed_text_layouts() {
        for version in [247, 290, 481, 500] {
            let state = NativeTextState::for_version(version).unwrap();
            assert_eq!(state.output_mode(), 1);
            assert_eq!(state.automatic(), (1, 1, 1));
            assert_eq!(state.returncode().controls(), b"CRP");
            assert_eq!(
                state.button_slots(),
                ([1, 13, 0x3ff, 0x3ff], [17, 0x3ff, 0x3ff, 0x3ff])
            );
        }
        let state = NativeTextState::for_version(555).unwrap();
        assert_eq!(state.output_mode(), 0);
        assert_eq!(state.automatic(), (0, 0, 0));
        assert!(NativeTextState::for_version(248).is_none());
    }

    #[test]
    fn button_settings_keep_full_key_indices_and_are_applied_before_click_suspends() {
        let mut state = NativeTextState::for_version(481).unwrap();
        let actions = state.apply(&text(&[
            (b"CLICKBUTTON", 0),
            (b"CLICKBUTTON2", 0x1_0000_0181),
            (b"CLICKBUTTON3", 959),
            (b"CLICKBUTTON4", -1),
            (b"SKIPBUTTON", 0x1_0000_0000),
            (b"SKIPBUTTON2", 387),
            (b"SKIPBUTTON3", 389),
            (b"SKIPBUTTON4", 391),
            (b"CLICK", 1),
        ]));
        assert!(actions.suspend);
        assert_eq!(actions.controls(), b"C");
        assert_eq!(
            state.button_slots(),
            ([0x3ff, 0x181, 959, u32::MAX], [0x3ff, 387, 389, 391])
        );
    }
    #[test]
    fn click_suspends_for_every_nonzero_stored_mode() {
        for mode in [1, 2, -1] {
            let mut state = NativeTextState::new(mode, 3, 5, 7);
            let actions = state.apply(&text(&[(b"CLICK", 1), (b"RETURN", 1)]));
            assert!(actions.suspend);
            assert_eq!(actions.controls(), b"C");
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ScriptLayout {
    Inline { return_word: bool },
    Split,
}

#[derive(Clone, Copy)]
pub(super) struct Profile {
    pub(super) script: ScriptLayout,
    /// Entries of the command table in every title this version was checked with.
    pub(super) commands: usize,
    pub(super) variable_extension: bool,
    pub(super) script_index_text_count: bool,
    pub(super) dimensions_offset: usize,
    pub(super) caption_offset: usize,
    pub(super) registers: RegisterLayout,
}

#[derive(Clone, Copy)]
pub(crate) struct RegisterLayout {
    pub(crate) loop_counter: u16,
    pub(crate) parameters: u16,
    pub(crate) returns: u16,
    pub(crate) task_parameters: Option<u16>,
    pub(crate) characters: u16,
    pub(crate) color_depth: Option<u16>,
    pub(crate) game_clock: Option<u16>,
    pub(crate) texture_backend: Option<u16>,
    pub(crate) word_text: Option<u16>,
    pub(crate) file_text: Option<u16>,
    pub(crate) left_button: u16,
    pub(crate) slots: usize,
}

impl RegisterLayout {
    /// The named key counters start at the left button in every version.
    pub(crate) fn is_key(&self, slot: u16) -> bool {
        (self.left_button..=self.left_button + 126).contains(&slot)
    }

    /// The same counters by virtual-key code.
    pub(crate) fn key_table(&self) -> u16 {
        self.left_button - 3
    }
}

const EARLY_REGISTERS: RegisterLayout = RegisterLayout {
    loop_counter: 32,
    parameters: 34,
    returns: 38,
    task_parameters: None,
    characters: 62,
    color_depth: Some(52),
    game_clock: None,
    texture_backend: None,
    word_text: Some(57),
    file_text: None,
    left_button: 80,
    slots: 8,
};

const MODERN: Profile = Profile {
    script: ScriptLayout::Split,
    commands: 119,
    variable_extension: true,
    script_index_text_count: true,
    dimensions_offset: 16,
    caption_offset: 76,
    registers: RegisterLayout {
        loop_counter: 48,
        parameters: 53,
        returns: 60,
        task_parameters: Some(50),
        characters: 127,
        color_depth: Some(114),
        game_clock: Some(111),
        texture_backend: Some(113),
        word_text: None,
        file_text: None,
        left_button: 147,
        slots: 16,
    },
};
const EARLY: Profile = Profile {
    script: ScriptLayout::Inline { return_word: false },
    commands: 85,
    variable_extension: false,
    script_index_text_count: false,
    dimensions_offset: 20,
    caption_offset: 48,
    registers: EARLY_REGISTERS,
};

pub(super) fn for_version(version: u32) -> Option<Profile> {
    Some(match version {
        247 => EARLY,
        290 => Profile {
            script: ScriptLayout::Inline { return_word: true },
            commands: 93,
            dimensions_offset: 16,
            caption_offset: 64,
            registers: RegisterLayout {
                characters: 64,
                color_depth: Some(54),
                word_text: None,
                left_button: 82,
                ..EARLY_REGISTERS
            },
            ..EARLY
        },
        481 => MODERN,
        555 => Profile {
            commands: 121,
            registers: RegisterLayout {
                file_text: Some(52),
                ..MODERN.registers
            },
            ..MODERN
        },
        500 => Profile {
            commands: 99,
            variable_extension: false,
            script_index_text_count: false,
            caption_offset: 64,
            registers: RegisterLayout {
                // The engine reads them at 0x41b181, 0x41ae3a and 0x41acfb.
                task_parameters: Some(42),
                characters: 75,
                color_depth: Some(62),
                texture_backend: Some(61),
                word_text: None,
                left_button: 95,
                slots: 10,
                ..EARLY_REGISTERS
            },
            ..MODERN
        },
        _ => return None,
    })
}

pub(crate) fn registers(version: u32) -> Option<RegisterLayout> {
    for_version(version).map(|profile| profile.registers)
}

#[cfg(test)]
mod tests {
    #[test]
    fn key_counters_cover_127_slots_in_every_version() {
        for (version, first, table) in [
            (247, 80, 77),
            (290, 82, 79),
            (481, 147, 144),
            (500, 95, 92),
            (555, 147, 144),
        ] {
            let layout = super::registers(version).unwrap();
            assert_eq!(layout.key_table(), table);
            assert!(layout.is_key(first) && layout.is_key(first + 126));
            assert!(!layout.is_key(first - 1) && !layout.is_key(first + 127));
        }
    }
}

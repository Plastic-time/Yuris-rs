#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ScriptLayout {
    Inline { return_word: bool },
    Split,
}

#[derive(Clone, Copy)]
pub(super) struct Profile {
    pub(super) script: ScriptLayout,
    pub(super) variable_extension: bool,
    pub(super) script_index_text_count: bool,
    pub(super) dimensions_offset: usize,
    pub(super) caption_offset: usize,
}

const MODERN: Profile = Profile {
    script: ScriptLayout::Split,
    variable_extension: true,
    script_index_text_count: true,
    dimensions_offset: 16,
    caption_offset: 76,
};
const EARLY: Profile = Profile {
    script: ScriptLayout::Inline { return_word: false },
    variable_extension: false,
    script_index_text_count: false,
    dimensions_offset: 20,
    caption_offset: 48,
};

pub(super) fn for_version(version: u32) -> Option<Profile> {
    Some(match version {
        247 => EARLY,
        290 => Profile {
            script: ScriptLayout::Inline { return_word: true },
            dimensions_offset: 16,
            caption_offset: 64,
            ..EARLY
        },
        481 | 555 => MODERN,
        500 => Profile {
            variable_extension: false,
            script_index_text_count: false,
            caption_offset: 64,
            ..MODERN
        },
        _ => return None,
    })
}

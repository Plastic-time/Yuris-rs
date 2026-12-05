/// Native path bytes captured once by the host before script execution.
/// None means unknown; Some(empty) is a known empty native string.
pub struct SystemPaths {
    pub save_path: Option<Vec<u8>>,
    pub app_data: Option<Vec<u8>>,
    pub documents: Option<Vec<u8>>,
    pub save_mode: u8,
}

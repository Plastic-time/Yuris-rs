use super::Fault;
use super::value::{Bytes, Place, Selection, Value};

/// Native path bytes captured once by the host before script execution.
/// None means unknown; Some(empty) is a known empty native string.
#[derive(Clone)]
pub struct SystemPaths {
    pub save_path: Option<Vec<u8>>,
    pub app_data: Option<Vec<u8>>,
    pub documents: Option<Vec<u8>>,
    pub save_mode: u8,
}

pub(super) struct Paths<'a> {
    version: u32,
    save_path: Option<Bytes<'a>>,
    app_data: Option<Bytes<'a>>,
    documents: Option<Bytes<'a>>,
    save_mode: u8,
}

impl<'a> Paths<'a> {
    pub(super) fn new(version: u32, paths: SystemPaths) -> Result<Self, Fault> {
        Ok(Self {
            version,
            save_path: paths.save_path.map(Bytes::owned).transpose()?,
            app_data: paths.app_data.map(Bytes::owned).transpose()?,
            documents: paths.documents.map(Bytes::owned).transpose()?,
            save_mode: paths.save_mode,
        })
    }

    pub(super) fn read(&self, place: &Place) -> Option<Result<Value<'a>, Fault>> {
        if place.selection != Selection::Scalar {
            return None;
        }
        let path = match (self.version, place.prefix, place.slot) {
            (290, b'$', 52) | (500, b'$', 57) | (481 | 555, b'$', 105) => &self.save_path,
            (481 | 555, b'$', 106) => &self.app_data,
            (481 | 555, b'$', 107) => &self.documents,
            (481 | 555, b'@', 112) => return Some(Ok(Value::Integer(i64::from(self.save_mode)))),
            _ => return None,
        };
        Some(
            path.clone()
                .map(Value::String)
                .ok_or(Fault::Unsupported("unknown system path")),
        )
    }
}

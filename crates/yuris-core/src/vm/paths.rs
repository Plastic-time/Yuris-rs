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
    save_path: Option<Bytes<'a>>,
    app_data: Option<Bytes<'a>>,
    documents: Option<Bytes<'a>>,
    save_mode: u8,
}

impl<'a> Paths<'a> {
    pub(super) fn new(paths: SystemPaths) -> Result<Self, Fault> {
        Ok(Self {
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
        let path = match (place.prefix, place.slot) {
            (b'$', 105) => &self.save_path,
            (b'$', 106) => &self.app_data,
            (b'$', 107) => &self.documents,
            (b'@', 112) => return Some(Ok(Value::Integer(i64::from(self.save_mode)))),
            _ => return None,
        };
        Some(
            path.clone()
                .map(Value::String)
                .ok_or(Fault::Unsupported("unknown system path")),
        )
    }
}

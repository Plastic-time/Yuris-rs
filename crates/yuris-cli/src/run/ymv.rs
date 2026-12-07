use std::io;

use yuris_core::vm::{YmvInfo, YmvOperation, YmvTarget};
use yuris_host::{MAX_FILE_BYTES, Ymv};

use super::{
    Assets,
    layer::Layers,
    render::graphics::{self, Graphics},
};

#[cfg(test)]
mod tests;

// Tests reach the limit with small fixtures.
const RETAINED_LIMIT: usize = if cfg!(test) {
    64 * 1024
} else {
    768 * 1024 * 1024
};

#[derive(Default)]
pub(super) struct Global {
    source: Option<Ymv>,
    info: YmvInfo,
}

pub(super) struct Outcome {
    pub(super) info: Option<YmvInfo>,
    pub(super) frame_drawn: bool,
}

fn info(source: &Ymv) -> YmvInfo {
    let meta = source.info();
    YmvInfo {
        frames: meta.frames,
        width: meta.width,
        height: meta.height,
        fps: meta.fps,
    }
}

enum Target<'a> {
    Draw(&'a mut yuris_host::Layer),
    Text(&'a mut super::layer::Layer),
}

impl Target<'_> {
    fn source(&mut self) -> &mut Option<Ymv> {
        match self {
            Self::Draw(layer) => &mut layer.ymv,
            Self::Text(layer) => &mut layer.ymv,
        }
    }
}

impl Global {
    pub(super) fn command(
        &mut self,
        version: u32,
        target: Option<YmvTarget<'_>>,
        operation: YmvOperation<'_>,
        assets: (&mut Assets, bool),
        graphics: Option<&mut Graphics>,
        layers: &mut Layers,
    ) -> io::Result<Outcome> {
        let (assets, pack_first) = assets;
        // The name loses a trailing separator before the image lookup
        // (481 `0x45a7a4`, `0x414779`).
        let target = target.map(|target| YmvTarget {
            id: match (target.number, target.id) {
                (None, [name @ .., b'/']) => name,
                (_, name) => name,
            },
            ..target
        });
        let mut graphics = graphics;
        let mut selected = if let Some(target) = target {
            if let Some(graphics) = graphics.as_deref_mut() {
                let name = graphics::id(target.id)?;
                let (key, number) = graphics.layer_key(&name, target.number);
                let layer = graphics
                    .scene
                    .get_mut(key.as_ref(), number.unwrap_or_default(), false)?
                    .filter(|_| !key.ends_with('/'))
                    .ok_or_else(|| invalid("ID does not name an existing CG layer"))?;
                Some(Target::Draw(layer))
            } else {
                let mut name = target.id.to_vec();
                if let Some(number) = target.number {
                    name.extend_from_slice(format!(".{number}").as_bytes());
                }
                let layer = layers
                    .get_mut(&name, 0)
                    .filter(|_| !name.ends_with(b"/"))
                    .ok_or_else(|| invalid("ID does not name an existing CG layer"))?;
                Some(Target::Text(layer))
            }
        } else {
            None
        };
        let mut frame_drawn = false;
        let result = match operation {
            YmvOperation::Info => {
                if version == 500 {
                    Some(self.info)
                } else {
                    selected
                        .as_mut()
                        .and_then(|target| target.source().as_ref().map(info))
                }
            }
            YmvOperation::Load(name) => {
                if version == 500 {
                    // The older global loader releases first, including when
                    // the replacement lookup fails. Other metadata survives.
                    self.source = None;
                    self.info.frames = 0;
                }
                let bytes = assets
                    .read_native_resource(name, MAX_FILE_BYTES, version, pack_first)?
                    .bytes;
                if version == 500 {
                    let source = Ymv::new(bytes)?;
                    self.info = info(&source);
                    self.source = Some(source);
                } else if let Some(target) = selected.as_mut() {
                    *target.source() = Some(Ymv::new(bytes)?);
                }
                // Without ID, 481 and 555 crash attaching the file they read
                // (`0x45a888`, `0x458660`). Here it is dropped unparsed.
                None
            }
            YmvOperation::Frame(frame) => {
                if let Some(target) = &mut selected {
                    let source = if version == 500 {
                        &mut self.source
                    } else {
                        target.source()
                    };
                    if let Some(source) = source {
                        let frame = frame.clamp(0, source.info().frames - 1) as usize;
                        match target {
                            Target::Draw(layer) => {
                                let source = if version == 500 {
                                    self.source.as_mut().unwrap()
                                } else {
                                    layer.ymv.as_mut().unwrap()
                                };
                                layer.bitmap = Some(source.frame(frame, version)?);
                                frame_drawn = true;
                            }
                            Target::Text(layer) => {
                                let source = if version == 500 {
                                    self.source.as_ref().unwrap()
                                } else {
                                    layer.ymv.as_ref().unwrap()
                                };
                                (layer.width, layer.height) = source.frame_size(frame)?;
                            }
                        }
                    }
                }
                None
            }
            YmvOperation::End => {
                if version == 500 {
                    self.source = None;
                    self.info.frames = 0;
                } else if let Some(target) = &mut selected {
                    *target.source() = None;
                }
                None
            }
        };
        let global = self.source.as_ref().map_or(0, Ymv::retained_bytes);
        let retained = global
            + graphics.as_ref().map_or_else(
                || layers.ymv_bytes(),
                |graphics| graphics.scene.bitmap_bytes(),
            );
        if retained > RETAINED_LIMIT {
            return Err(invalid("retained resources exceed 768 MiB"));
        }
        Ok(Outcome {
            info: result,
            frame_drawn,
        })
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("YMV {message}"))
}

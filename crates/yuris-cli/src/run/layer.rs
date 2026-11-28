use std::{collections::HashMap, io};

use yuris_core::vm::LayerOperation;

type Properties = HashMap<i64, Layer>;
const MAX_LAYERS: usize = 16_384;
const MAX_LAYER_NAME: usize = 4_096;

#[derive(Default)]
pub(super) struct Layers {
    groups: HashMap<Vec<u8>, Properties>,
    count: usize,
}

struct Layer {
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    enabled: i64,
}

impl Layers {
    pub(super) fn apply(
        &mut self,
        name: &[u8],
        number: i64,
        command: LayerOperation<'_>,
        dimensions: (i64, i64),
    ) -> io::Result<Option<i64>> {
        match command {
            LayerOperation::Change(update) => {
                if update.create && !self.groups.contains_key(name) {
                    if name.len() > MAX_LAYER_NAME || self.count == MAX_LAYERS {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "virtual layer limit",
                        ));
                    }
                    self.groups.try_reserve(1).map_err(io::Error::other)?;
                    self.groups.insert(name.to_vec(), HashMap::new());
                }
                if let Some(group) = self.groups.get_mut(name) {
                    if update.create && !group.contains_key(&number) {
                        if self.count == MAX_LAYERS {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "virtual layer limit",
                            ));
                        }
                        group.try_reserve(1).map_err(io::Error::other)?;
                        group.insert(
                            number,
                            Layer {
                                x: 0,
                                y: 0,
                                width: dimensions.0,
                                height: dimensions.1,
                                enabled: 1,
                            },
                        );
                        self.count += 1;
                    }
                    if let Some(layer) = group.get_mut(&number) {
                        layer.x = update.x.unwrap_or(layer.x);
                        layer.y = update.y.unwrap_or(layer.y);
                        layer.width = update.width.unwrap_or(layer.width);
                        layer.height = update.height.unwrap_or(layer.height);
                        layer.enabled = update.enabled.unwrap_or(layer.enabled);
                    }
                }
                Ok(None)
            }
            LayerOperation::Remove => {
                if number == 0 {
                    if let Some(group) = self.groups.remove(name) {
                        self.count -= group.len();
                    }
                } else if let Some(group) = self.groups.get_mut(name) {
                    self.count -= usize::from(group.remove(&number).is_some());
                    if group.is_empty() {
                        self.groups.remove(name);
                    }
                }
                Ok(None)
            }
            LayerOperation::Query(which) => {
                let layer = self.groups.get(name).and_then(|group| group.get(&number));
                Ok(Some(layer.map_or(0, |layer| match which {
                    b"EXIST" => 1,
                    b"X" => layer.x,
                    b"Y" => layer.y,
                    b"SX" => layer.width,
                    b"SY" => layer.height,
                    b"E" => layer.enabled,
                    _ => 0,
                })))
            }
        }
    }
}

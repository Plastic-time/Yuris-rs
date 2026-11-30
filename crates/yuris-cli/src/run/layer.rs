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

pub(super) struct Layer {
    x: i64,
    y: i64,
    pub(super) width: i64,
    pub(super) height: i64,
    enabled: i64,
    pub(super) ymv: Option<yuris_host::Ymv>,
}

impl Layers {
    pub(super) fn get_mut(&mut self, name: &[u8], number: i64) -> Option<&mut Layer> {
        let (name, number) = layer_key(name, number);
        self.groups.get_mut(&name)?.get_mut(&number)
    }

    pub(super) fn ymv_bytes(&self) -> usize {
        self.groups
            .values()
            .flat_map(|group| group.values())
            .filter_map(|layer| layer.ymv.as_ref())
            .map(yuris_host::Ymv::retained_bytes)
            .sum()
    }

    pub(super) fn apply(
        &mut self,
        name: &[u8],
        number: i64,
        command: LayerOperation<'_>,
        dimensions: (i64, i64),
    ) -> io::Result<Option<i64>> {
        let (name, number) = layer_key(name, number);
        let name = name.as_slice();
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
                                ymv: None,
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
                if number == 0
                    && name.ends_with(b"/")
                    && self
                        .groups
                        .get(name)
                        .is_some_and(|group| group.contains_key(&0))
                {
                    let names: Vec<_> = self
                        .groups
                        .keys()
                        .filter(|id| id.starts_with(name))
                        .cloned()
                        .collect();
                    for id in names {
                        self.count -= self.groups.remove(&id).unwrap().len();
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

fn layer_key(name: &[u8], number: i64) -> (Vec<u8>, i64) {
    if number != 0 && name.ends_with(b"/") {
        let mut key = name.to_vec();
        key.extend_from_slice(format!(".{number}").as_bytes());
        return (key, 0);
    }
    if number == 0
        && let Some(dot) = name.iter().rposition(|&byte| byte == b'.')
        && !name[..dot].ends_with(b"/")
        && let Ok(suffix) = std::str::from_utf8(&name[dot + 1..])
        && let Ok(parsed) = suffix.parse::<i64>()
        && parsed != 0
        && suffix == parsed.to_string()
    {
        return (name[..dot].to_vec(), parsed);
    }
    (name.to_vec(), number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yuris_core::vm::LayerChange;

    #[test]
    fn layer_numbers_headless_names_and_end_match_the_scene() {
        let mut layers = Layers::default();
        for (name, number, x) in [
            (b"x".as_slice(), 0, 11),
            (b"x.0", 0, 23),
            (b"x", 2, 37),
            (b"x.00", 0, 41),
            (b"x.0", 2, 53),
        ] {
            layers
                .apply(
                    name,
                    number,
                    LayerOperation::Change(LayerChange {
                        create: true,
                        x: Some(x),
                        ..LayerChange::default()
                    }),
                    (2, 1),
                )
                .unwrap();
        }
        for (name, x) in [
            (b"x".as_slice(), 11),
            (b"x.0", 23),
            (b"x.2", 37),
            (b"x.00", 41),
            (b"x.0.2", 53),
        ] {
            assert_eq!(
                layers
                    .apply(name, 0, LayerOperation::Query(b"X"), (2, 1))
                    .unwrap(),
                Some(x)
            );
        }
        layers
            .apply(b"x", 0, LayerOperation::Remove, (2, 1))
            .unwrap();
        for (name, number, exists) in [
            (b"x".as_slice(), 0, 0),
            (b"x.0".as_slice(), 0, 1),
            (b"x".as_slice(), 2, 1),
        ] {
            assert_eq!(
                layers
                    .apply(name, number, LayerOperation::Query(b"EXIST"), (2, 1))
                    .unwrap(),
                Some(exists)
            );
        }
        assert_eq!(layers.count, 4);
    }
}

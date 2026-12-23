use std::{collections::HashMap, io};

use yuris_core::vm::LayerOperation;
use yuris_host::{layer_key, main_layer_name};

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
        let (name, number) = layer_key(main_layer_name(name), number);
        self.groups.get_mut(name.as_ref())?.get_mut(&number)
    }

    pub(super) fn ymv_bytes(&self) -> usize {
        self.groups
            .values()
            .flat_map(|group| group.values())
            .filter_map(|layer| layer.ymv.as_ref())
            .map(yuris_host::Ymv::retained_bytes)
            .sum()
    }

    // The caller already resolved the native name into a storage key.
    fn create_layer(&mut self, name: &[u8], number: i64, dimensions: (i64, i64)) -> io::Result<()> {
        if !self.groups.contains_key(name) {
            if name.len() > MAX_LAYER_NAME || self.count == MAX_LAYERS {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "virtual layer limit",
                ));
            }
            self.groups.try_reserve(1).map_err(io::Error::other)?;
            self.groups.insert(name.to_vec(), HashMap::new());
        }
        let group = self.groups.get_mut(name).ok_or_else(invalid_state)?;
        if !group.contains_key(&number) {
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
        Ok(())
    }

    pub(super) fn apply(
        &mut self,
        name: &[u8],
        number: i64,
        command: LayerOperation<'_>,
        dimensions: (i64, i64),
    ) -> io::Result<Option<i64>> {
        let (name, number) = layer_key(main_layer_name(name), number);
        let name = name.as_ref();
        match command {
            LayerOperation::Change(update) => {
                if update.create {
                    self.create_layer(name, number, dimensions)?;
                }
                if let Some(group) = self.groups.get_mut(name)
                    && let Some(layer) = group.get_mut(&number)
                {
                    layer.x = update.x.unwrap_or(layer.x);
                    layer.y = update.y.unwrap_or(layer.y);
                    layer.width = update.width.unwrap_or(layer.width);
                    layer.height = update.height.unwrap_or(layer.height);
                    layer.enabled = update.enabled.unwrap_or(layer.enabled);
                }
                Ok(None)
            }
            LayerOperation::Ensure => {
                self.create_layer(name, number, (1, 1))?;
                Ok(None)
            }
            LayerOperation::Copy {
                destination,
                area,
                properties,
            } => {
                let (destination, slot) = layer_key(main_layer_name(destination), 0);
                let Some(source) = self.groups.get(name).and_then(|group| group.get(&number))
                else {
                    return Ok(None);
                };
                let (x, y, enabled) = (source.x, source.y, source.enabled);
                let Some((width, height)) = copied_size((source.width, source.height), area) else {
                    return Ok(None);
                };
                self.create_layer(&destination, slot, (1, 1))?;
                let target = self
                    .groups
                    .get_mut(destination.as_ref())
                    .and_then(|group| group.get_mut(&slot))
                    .ok_or_else(invalid_state)?;
                (target.width, target.height) = (width, height);
                if properties {
                    (target.x, target.y, target.enabled) = (x, y, enabled);
                }
                Ok(None)
            }
            LayerOperation::Swap {
                destination,
                restore_presentation,
            } => {
                let (destination, slot) = layer_key(main_layer_name(destination), 0);
                if name == destination && number == slot
                    || !self
                        .groups
                        .get(name)
                        .is_some_and(|group| group.contains_key(&number))
                {
                    return Ok(None);
                }
                self.create_layer(&destination, slot, (1, 1))?;
                let (source, target) = if name == destination {
                    let group = self.groups.get_mut(name).ok_or_else(invalid_state)?;
                    let [Some(source), Some(target)] = group.get_disjoint_mut([&number, &slot])
                    else {
                        return Err(invalid_state());
                    };
                    (source, target)
                } else {
                    let [Some(source), Some(target)] =
                        self.groups.get_disjoint_mut([name, destination.as_ref()])
                    else {
                        return Err(invalid_state());
                    };
                    (
                        source.get_mut(&number).ok_or_else(invalid_state)?,
                        target.get_mut(&slot).ok_or_else(invalid_state)?,
                    )
                };
                std::mem::swap(&mut source.width, &mut target.width);
                std::mem::swap(&mut source.height, &mut target.height);
                std::mem::swap(&mut source.ymv, &mut target.ymv);
                if !restore_presentation {
                    std::mem::swap(&mut source.enabled, &mut target.enabled);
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

/// The size of a copy of the inclusive area. An inverted area copies nothing.
fn copied_size(size: (i64, i64), area: [Option<i64>; 4]) -> Option<(i64, i64)> {
    let [x, y, x2, y2] = area;
    let length = |length: i64, from: Option<i64>, to: Option<i64>| {
        if length <= 0 {
            return Some(0);
        }
        let end = |value: Option<i64>, default| {
            value.map_or(default, |value| {
                i64::from(value as i32).clamp(0, length - 1)
            })
        };
        let copied = end(to, length - 1) - end(from, 0) + 1;
        (copied >= 0).then_some(copied)
    };
    Some((length(size.0, x, x2)?, length(size.1, y, y2)?))
}

fn invalid_state() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "virtual layer state is inconsistent",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use yuris_core::vm::LayerChange;

    mod swap;

    #[test]
    fn ending_a_group_ends_its_members_and_frees_their_places() {
        let mut layers = Layers::default();
        for name in [b"g/".as_slice(), b"g/a", b"g/sub/b", b"g.1", b"gg/a"] {
            let change = LayerChange {
                create: true,
                ..LayerChange::default()
            };
            layers
                .apply(name, 0, LayerOperation::Change(change), (1, 1))
                .unwrap();
        }
        layers
            .apply(b"g/", 0, LayerOperation::Remove, (1, 1))
            .unwrap();
        for (name, exists) in [
            (b"g/".as_slice(), 0),
            (b"g/a", 0),
            (b"g/sub/b", 0),
            (b"g.1", 1),
            (b"gg/a", 1),
        ] {
            let found = layers.apply(name, 0, LayerOperation::Query(b"EXIST"), (1, 1));
            assert_eq!(found.unwrap(), Some(exists), "{}", name.escape_ascii());
        }
        assert_eq!(layers.count, 2);
        // A numbered name alone does not make the group.
        for (name, number) in [(b"n/".as_slice(), 2), (b"n/a", 0)] {
            let change = LayerChange {
                create: true,
                ..LayerChange::default()
            };
            layers
                .apply(name, number, LayerOperation::Change(change), (1, 1))
                .unwrap();
        }
        layers
            .apply(b"n/", 0, LayerOperation::Remove, (1, 1))
            .unwrap();
        let found = layers.apply(b"n/a", 0, LayerOperation::Query(b"EXIST"), (1, 1));
        assert_eq!(found.unwrap(), Some(1));
    }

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

use super::*;

fn put(layers: &mut Layers, name: &[u8], number: i64, values: [i64; 5]) {
    let [x, y, width, height, enabled] = values;
    layers
        .apply(
            name,
            number,
            LayerOperation::Change(LayerChange {
                create: true,
                x: Some(x),
                y: Some(y),
                width: Some(width),
                height: Some(height),
                enabled: Some(enabled),
            }),
            (1, 1),
        )
        .unwrap();
}

fn metadata(layers: &mut Layers, name: &[u8], number: i64) -> [i64; 5] {
    [b"X".as_slice(), b"Y", b"SX", b"SY", b"E"].map(|field| {
        layers
            .apply(name, number, LayerOperation::Query(field), (1, 1))
            .unwrap()
            .unwrap()
    })
}

fn swap(
    layers: &mut Layers,
    source: &[u8],
    number: i64,
    destination: &[u8],
    swap2: bool,
) -> io::Result<Option<i64>> {
    layers.apply(
        source,
        number,
        LayerOperation::Swap {
            destination,
            restore_presentation: swap2,
        },
        (1, 1),
    )
}

#[test]
fn layer_numbers_swap_nested_names_preserve_explicit_slots_zero_and_raw_bytes() {
    for base in [b"x".as_slice(), b"\x82\xa0"] {
        let source = [b":/W0/:/W0/".as_slice(), base, b".2"].concat();
        let full = [source.as_slice(), b".3"].concat();
        let destination = [full.as_slice(), b".0"].concat();
        let plain = [b":/W0/".as_slice(), base, b".2.3"].concat();
        let mut layers = Layers::default();
        put(&mut layers, &source, 3, [1, 2, 3, 2, 1]);
        put(&mut layers, &destination, 0, [3, 4, 7, 5, 1]);
        put(&mut layers, &plain, 0, [5, 6, 11, 13, 1]);
        assert_eq!(metadata(&mut layers, &full, 0), [1, 2, 3, 2, 1]);
        swap(&mut layers, &full, 0, &destination, false).unwrap();
        assert_eq!(metadata(&mut layers, &source, 3), [1, 2, 7, 5, 1]);
        assert_eq!(metadata(&mut layers, &destination, 0), [3, 4, 3, 2, 1]);
        assert_eq!(metadata(&mut layers, &plain, 0), [5, 6, 11, 13, 1]);
        assert_eq!(layers.count, 3);
    }
}

#[test]
fn layer_numbers_swap_missing_nested_source_does_not_use_a_plain_alias() {
    let mut layers = Layers::default();
    put(&mut layers, b"source", 0, [1, 2, 3, 2, 1]);
    swap(&mut layers, b":/W0/:/W0/source", 0, b"missing", false).unwrap();
    assert_eq!(layers.count, 1);
    assert_eq!(metadata(&mut layers, b"source", 0), [1, 2, 3, 2, 1]);
    assert_eq!(
        layers
            .apply(b"missing", 0, LayerOperation::Query(b"EXIST"), (1, 1))
            .unwrap(),
        Some(0)
    );
}

#[test]
fn layer_numbers_swap_two_slots_keep_positions_and_restore_enabled_only_for_swap2() {
    for swap2 in [false, true] {
        let mut layers = Layers::default();
        put(&mut layers, b"x", 1, [11, -13, 3, 2, 0]);
        put(&mut layers, b"x", 2, [23, 29, 7, 5, 1]);
        swap(&mut layers, b"x.1", 0, b"x.2", swap2).unwrap();
        assert_eq!(
            metadata(&mut layers, b"x", 1),
            [11, -13, 7, 5, i64::from(!swap2)]
        );
        assert_eq!(
            metadata(&mut layers, b"x", 2),
            [23, 29, 3, 2, i64::from(swap2)]
        );
        assert_eq!(layers.count, 2);
        assert_eq!(layers.groups.len(), 1);
    }
}

#[test]
fn layer_numbers_swap_main_window_alias_of_self_is_a_noop() {
    for (name, number, destination) in [
        (b"x".as_slice(), 2, b":/W0/x.2".as_slice()),
        (b":/w0/x.2", 0, b"x.2"),
        (b"x.0", 0, b":/W0/x.0"),
    ] {
        for swap2 in [false, true] {
            let mut layers = Layers::default();
            let original = [11, -13, 7, 5, 0];
            put(&mut layers, name, number, original);
            swap(&mut layers, name, number, destination, swap2).unwrap();
            assert_eq!(metadata(&mut layers, name, number), original);
            assert_eq!(metadata(&mut layers, destination, 0), original);
            assert_eq!(layers.count, 1);
        }
    }
}

#[test]
fn layer_numbers_swap_missing_source_does_not_create_a_destination() {
    let mut layers = Layers::default();
    let original = [11, -13, 7, 5, 0];
    put(&mut layers, b"x", 1, original);
    for swap2 in [false, true] {
        for (source, number, destination) in [
            (b"x".as_slice(), 2, b"x.3".as_slice()),
            (b"missing", 0, b"new"),
        ] {
            swap(&mut layers, source, number, destination, swap2).unwrap();
            assert_eq!(
                layers
                    .apply(destination, 0, LayerOperation::Query(b"EXIST"), (1, 1))
                    .unwrap(),
                Some(0)
            );
            assert_eq!(metadata(&mut layers, b"x", 1), original);
            assert_eq!(layers.count, 1);
            assert_eq!(layers.groups.len(), 1);
        }
    }
}

#[test]
fn a_copy_takes_the_clamped_area_and_only_copy_takes_the_properties() {
    for properties in [false, true] {
        for (area, size) in [
            ([None; 4], Some([7, 5])),
            ([Some(1), Some(2), Some(3), Some(4)], Some([3, 3])),
            ([Some(-9), None, Some(99), None], Some([7, 5])),
            ([Some(99), None, None, None], Some([1, 5])),
            ([Some(0x1_0000_0002), None, None, None], Some([5, 5])),
            ([Some(5), None, Some(3), None], None),
        ] {
            let mut layers = Layers::default();
            put(&mut layers, b"a", 0, [11, -13, 7, 5, 0]);
            put(&mut layers, b"b", 0, [3, 4, 2, 2, 1]);
            for source in [b"a".as_slice(), b"missing"] {
                let operation = LayerOperation::Copy {
                    destination: b"b",
                    area,
                    properties,
                };
                layers.apply(source, 0, operation, (1, 1)).unwrap();
            }
            let expected = match size {
                None => [3, 4, 2, 2, 1],
                Some([x, y]) if properties => [11, -13, x, y, 0],
                Some([x, y]) => [3, 4, x, y, 1],
            };
            assert_eq!(metadata(&mut layers, b"b", 0), expected, "{area:?}");
            assert_eq!(metadata(&mut layers, b"a", 0), [11, -13, 7, 5, 0]);
        }
    }
}

#[test]
fn layer_numbers_swap_missing_destination_receives_dimensions_and_keeps_name_positions() {
    for swap2 in [false, true] {
        let mut layers = Layers::default();
        put(&mut layers, b"x", 2, [11, -13, 7, 5, 0]);
        swap(&mut layers, b"x", 2, b"new.3", swap2).unwrap();
        assert_eq!(
            metadata(&mut layers, b"x", 2),
            [11, -13, 1, 1, i64::from(!swap2)]
        );
        assert_eq!(
            metadata(&mut layers, b"new", 3),
            [0, 0, 7, 5, i64::from(swap2)]
        );
        assert_eq!(layers.count, 2);
    }
}

#[test]
fn layer_numbers_swap_capacity_failure_keeps_the_actual_source() {
    let mut layers = Layers::default();
    for number in 0..MAX_LAYERS as i64 {
        put(&mut layers, b"full", number, [0, 0, 1, 1, 1]);
    }
    let original = [17, -19, 7, 5, 0];
    put(&mut layers, b"full", 2, original);
    for swap2 in [false, true] {
        for destination in [b"full.16384".as_slice(), b"new"] {
            let error = swap(&mut layers, b"full", 2, destination, swap2).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(metadata(&mut layers, b"full", 2), original);
            assert_eq!(layers.count, MAX_LAYERS);
            assert_eq!(layers.groups.len(), 1);
            assert_eq!(layers.groups[b"full".as_slice()].len(), MAX_LAYERS);
            assert_eq!(
                layers
                    .apply(destination, 0, LayerOperation::Query(b"EXIST"), (1, 1))
                    .unwrap(),
                Some(0)
            );
            assert_eq!(metadata(&mut layers, b"full", 0), [0, 0, 1, 1, 1]);
            assert_eq!(
                metadata(&mut layers, b"full", MAX_LAYERS as i64 - 1),
                [0, 0, 1, 1, 1]
            );
        }
    }
}

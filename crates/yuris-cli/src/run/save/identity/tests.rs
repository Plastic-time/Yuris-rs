use super::*;

fn producer(data: &[u8]) -> (usize, u32) {
    let image = Image::read(data).unwrap();
    for section in &image.sections {
        for (offset, bytes) in data[section.raw..section.raw + section.raw_length]
            .windows(PREFIX.len())
            .enumerate()
        {
            let entry = image.base + section.rva as u32 + offset as u32;
            if bytes == PREFIX && candidate(&image, entry).is_some() {
                return (section.raw + offset, entry);
            }
        }
    }
    panic!("no producer in the selected engine fixture");
}

fn set(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn malformed_or_unselected_images_are_not_identities() {
    for bytes in [b"".as_slice(), b"MZ", b"Whirlpool drapri", &[0; 128]] {
        assert_eq!(identify(bytes), None);
    }
    assert_eq!(identify(&vec![0; MAX_IMAGE + 1]), None);
}

#[test]
fn identity_comes_from_the_selected_references_and_not_unreferenced_text() {
    let Some(mut data) = crate::run::save::tests::drapri_image() else {
        return;
    };
    let expected = Identity {
        vendor: b"Whirlpool".to_vec(),
        product: b"drapri".to_vec(),
    };
    assert_eq!(identify(&data), Some(expected));
    data.extend_from_slice(b"Unreferenced_SaveData\\another-game\\save\\\0");
    assert_eq!(identify(&data).unwrap().product, b"drapri");
    let (at, _) = producer(&data);
    let product = word(&data, at + 209).unwrap();
    let offset = {
        let image = Image::read(&data).unwrap();
        let section = image.section(product, 1, READ).unwrap();
        section.raw + (product - image.base) as usize - section.rva
    };
    data[offset..offset + 5].copy_from_slice(b"demo\0");
    assert_eq!(identify(&data).unwrap().product, b"demo");
}

#[test]
fn opcode_role_literal_and_formatter_changes_are_not_guessed() {
    let Some(data) = crate::run::save::tests::drapri_image() else {
        return;
    };
    let (at, entry) = producer(&data);
    let body = &data[at..at + 490];
    let formatter_va = target(entry, body, 225).unwrap();
    let (filename_at, formatter_at) = {
        let image = Image::read(&data).unwrap();
        let raw = |va| {
            let s = image.section(va, 1, READ).unwrap();
            s.raw + (va - image.base) as usize - s.rva
        };
        (raw(word(body, 39).unwrap()), raw(formatter_va))
    };
    for kind in 0..7 {
        let mut bad = data.clone();
        match kind {
            0 => bad[at + 30] ^= 1,
            1 => bad[at + 153] ^= 1,
            2 => {
                let alias = word(body, 233).unwrap();
                for &offset in ROLES[11] {
                    set(&mut bad, at + offset, alias);
                }
            }
            3 => bad[filename_at] = b'/',
            4 => bad[formatter_at] ^= 1,
            5 => {
                for &offset in ROLES[3] {
                    set(&mut bad, at + offset, 0);
                }
            }
            6 => {
                let pe = word(&bad, 0x3c).unwrap() as usize;
                bad[pe + 24..pe + 26].copy_from_slice(&0x20bu16.to_le_bytes());
            }
            _ => unreachable!(),
        }
        assert_eq!(identify(&bad), None, "mutation {kind}");
    }
    for length in [0, 1, 63, 64, 256, data.len() / 2] {
        assert_eq!(identify(&data[..length]), None, "truncated {length}");
    }
}

#[test]
fn a_second_full_producer_is_ambiguous_even_without_another_caller() {
    let Some(mut data) = crate::run::save::tests::drapri_image() else {
        return;
    };
    let (at, entry) = producer(&data);
    let mut body = data[at..at + 490].to_vec();
    let (copy_at, copy_va) = {
        let image = Image::read(&data).unwrap();
        let section = image.section(entry, 490, READ | EXECUTE).unwrap();
        (
            section.raw + section.raw_length - 512,
            image.base + section.rva as u32 + section.raw_length as u32 - 512,
        )
    };
    assert!(copy_at.abs_diff(at) > 490);
    for offset in CALLS {
        let callee = target(entry, &body, offset).unwrap();
        set(
            &mut body,
            offset,
            (i64::from(callee) - i64::from(copy_va) - offset as i64 - 4) as i32 as u32,
        );
    }
    data[copy_at..copy_at + 490].copy_from_slice(&body);
    assert!(candidate(&Image::read(&data).unwrap(), copy_va).is_some());
    assert_eq!(identify(&data), None);
}

use std::collections::HashMap;

use super::Fault;
use super::format::{Codec, MAX_FILE, Record, pack, unpack};

pub(super) const SLOTS: usize = 500;
const HEADERS: usize = SLOTS * 8;

#[derive(Default)]
pub(super) struct Bank {
    slots: HashMap<usize, Slot>,
}

struct Slot {
    bytes: Vec<u8>,
    stored: bool,
}

impl Bank {
    pub fn get(&self, slot: usize) -> Option<&[u8]> {
        self.slots.get(&slot).map(|slot| slot.bytes.as_slice())
    }

    pub fn replace(&mut self, slot: usize, bytes: Vec<u8>) -> Result<(), Fault> {
        self.slots
            .iter()
            .filter(|&(&number, _)| number != slot)
            .try_fold(HEADERS + bytes.len(), |length, (_, slot)| {
                length.checked_add(slot.bytes.len())
            })
            .filter(|&length| length <= MAX_FILE)
            .ok_or(Fault::Invalid("save memory bank byte limit"))?;
        if !self.slots.contains_key(&slot) {
            self.slots.try_reserve(1).map_err(Fault::Allocation)?;
        }
        self.slots.insert(
            slot,
            Slot {
                bytes,
                stored: true,
            },
        );
        Ok(())
    }

    pub fn restore(&mut self, record: &Record) -> Result<(), Fault> {
        let decoded = Self::unpack(record)?;
        self.slots
            .iter()
            .filter(|(number, _)| !decoded.slots.contains_key(number))
            .map(|(_, slot)| slot)
            .chain(decoded.slots.values())
            .try_fold(HEADERS, |total, slot| total.checked_add(slot.bytes.len()))
            .filter(|&total| total <= MAX_FILE)
            .ok_or(Fault::Invalid("save memory bank byte limit"))?;
        let additional = decoded
            .slots
            .keys()
            .filter(|number| !self.slots.contains_key(number))
            .count();
        self.slots
            .try_reserve(additional)
            .map_err(Fault::Allocation)?;
        // Native unpack clears used lengths while retaining empty-slot buffers.
        for slot in self.slots.values_mut() {
            slot.stored = false;
        }
        for (number, slot) in decoded.slots {
            self.slots.insert(number, slot);
        }
        Ok(())
    }

    pub fn pack(&self) -> Result<Record, Fault> {
        let mut payload = Vec::new();
        let mut raw_length = HEADERS;
        for slot in 0..SLOTS {
            let bytes = self
                .slots
                .get(&slot)
                .filter(|slot| slot.stored)
                .map(|slot| slot.bytes.as_slice())
                .unwrap_or_default();
            let packed = if bytes.is_empty() {
                Vec::new()
            } else {
                pack(bytes, Codec::Zlib)?
            };
            raw_length = raw_length
                .checked_add(bytes.len())
                .filter(|&length| length <= MAX_FILE)
                .ok_or(Fault::Invalid("save memory bank byte limit"))?;
            append(&mut payload, &(bytes.len() as u32).to_le_bytes())?;
            append(&mut payload, &(packed.len() as u32).to_le_bytes())?;
            append(&mut payload, &packed)?;
        }
        Ok(Record {
            kind: 0,
            aux: 1,
            variable: 0,
            raw_length: raw_length as u32,
            payload,
        })
    }

    fn unpack(record: &Record) -> Result<Self, Fault> {
        let mut input = record.payload.as_slice();
        let mut bank = Self::default();
        let mut total = HEADERS;
        for slot in 0..SLOTS {
            let raw_length = word(&mut input)?;
            let packed_length = word(&mut input)?;
            if raw_length == 0 {
                // The native Snappy path can leave a bound here without bytes.
                continue;
            }
            total = total
                .checked_add(raw_length)
                .filter(|&length| length <= MAX_FILE)
                .ok_or(Fault::Invalid("save memory bank byte limit"))?;
            let packed = take(&mut input, packed_length)?;
            let bytes = unpack(packed, raw_length, Codec::Zlib)?;
            bank.slots.try_reserve(1).map_err(Fault::Allocation)?;
            bank.slots.insert(
                slot,
                Slot {
                    bytes,
                    stored: true,
                },
            );
        }
        if !input.is_empty() {
            return Err(Fault::Invalid("save memory bundle trailing bytes"));
        }
        Ok(bank)
    }
}

fn append(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), Fault> {
    output
        .len()
        .checked_add(bytes.len())
        .filter(|&length| length <= MAX_FILE)
        .ok_or(Fault::Invalid("save memory bundle byte limit"))?;
    output
        .try_reserve_exact(bytes.len())
        .map_err(Fault::Allocation)?;
    output.extend_from_slice(bytes);
    Ok(())
}

fn take<'a>(input: &mut &'a [u8], length: usize) -> Result<&'a [u8], Fault> {
    let bytes = input
        .get(..length)
        .ok_or(Fault::Invalid("truncated save memory bundle"))?;
    *input = &input[length..];
    Ok(bytes)
}

fn word(input: &mut &[u8]) -> Result<usize, Fault> {
    let bytes = take(input, 4)?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundles_preserve_slot_bytes_and_account_for_all_500_headers() {
        let mut bank = Bank::default();
        bank.replace(0, vec![1, 2, 3]).unwrap();
        bank.replace(499, 0x8000_0000_0000_0000u64.to_le_bytes().to_vec())
            .unwrap();
        let record = bank.pack().unwrap();
        assert_eq!(record.kind, 0);
        assert_eq!(record.aux, 1);
        assert_eq!(record.variable, 0);
        assert_eq!(record.raw_length, HEADERS as u32 + 11);
        let loaded = Bank::unpack(&record).unwrap();
        assert_eq!(loaded.get(0), bank.get(0));
        assert_eq!(loaded.get(499), bank.get(499));
        assert!(loaded.get(1).is_none());
    }

    #[test]
    fn empty_slot_bounds_do_not_consume_payload_bytes() {
        let mut bank = Bank::default();
        bank.replace(499, b"opaque slot bytes".to_vec()).unwrap();
        let mut record = bank.pack().unwrap();
        for index in 0..499 {
            record.payload[index * 8 + 4..index * 8 + 8].copy_from_slice(&32u32.to_le_bytes());
        }
        // Native unpacking skips the bound when the raw length is zero.
        record.raw_length = 0;
        let loaded = Bank::unpack(&record).unwrap();
        assert_eq!(loaded.get(499), Some(b"opaque slot bytes".as_slice()));
        assert!(loaded.get(0).is_none());
    }

    #[test]
    fn malformed_bundles_reject_lengths_before_expanding_them() {
        let mut bank = Bank::default();
        bank.replace(0, b"first".to_vec()).unwrap();
        let record = bank.pack().unwrap();
        for length in [0, 1, 7, 10, record.payload.len() - 1] {
            let mut broken = record.clone();
            broken.payload.truncate(length);
            assert!(Bank::unpack(&broken).is_err(), "length {length}");
        }
        let mut oversized = record.clone();
        oversized.payload[..4].copy_from_slice(&(MAX_FILE as u32).to_le_bytes());
        assert!(matches!(
            Bank::unpack(&oversized),
            Err(Fault::Invalid("save memory bank byte limit"))
        ));
        let mut truncated = record.clone();
        truncated.payload[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Bank::unpack(&truncated).is_err());
        let mut trailing = record;
        trailing.payload.push(0);
        assert!(Bank::unpack(&trailing).is_err());
    }

    #[test]
    fn restoring_empty_slots_retains_readable_bytes_but_does_not_repack_them() {
        let mut bank = Bank::default();
        bank.replace(17, b"previous container".to_vec()).unwrap();
        let empty = Bank::default().pack().unwrap();
        bank.restore(&empty).unwrap();
        assert_eq!(bank.get(17), Some(b"previous container".as_slice()));
        assert_eq!(bank.pack().unwrap(), empty);
        bank.replace(17, b"replacement".to_vec()).unwrap();
        let loaded = Bank::unpack(&bank.pack().unwrap()).unwrap();
        assert_eq!(loaded.get(17), Some(b"replacement".as_slice()));
    }

    #[test]
    fn a_bad_later_slot_does_not_partially_restore_the_bank() {
        let mut bank = Bank::default();
        bank.replace(0, b"previous".to_vec()).unwrap();
        let previous = bank.pack().unwrap();
        let mut incoming = Bank::default();
        incoming.replace(0, b"changed".to_vec()).unwrap();
        incoming.replace(1, b"second".to_vec()).unwrap();
        let mut broken = incoming.pack().unwrap();
        let first_length = u32::from_le_bytes(broken.payload[4..8].try_into().unwrap()) as usize;
        broken.payload[8 + first_length + 8] = 0;
        assert!(bank.restore(&broken).is_err());
        assert_eq!(bank.pack().unwrap(), previous);
        assert!(bank.get(1).is_none());
    }
}

//! A hash map for the VM's own small integer keys. Scripts cannot choose
//! keys freely enough to need the standard library's keyed hash, and every
//! variable access pays for one.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

pub(super) type SlotMap<K, V> = HashMap<K, V, BuildHasherDefault<SlotHasher>>;
pub(super) type SlotSet<K> = HashSet<K, BuildHasherDefault<SlotHasher>>;

#[derive(Default)]
pub(super) struct SlotHasher(u64);

impl SlotHasher {
    fn mix(&mut self, value: u64) {
        let mixed = (self.0.rotate_left(5) ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        // The table takes its position from the low bits.
        self.0 = mixed ^ (mixed >> 32);
    }
}

impl Hasher for SlotHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.mix(u64::from(byte));
        }
    }

    fn write_u16(&mut self, value: u16) {
        self.mix(u64::from(value));
    }

    fn write_u32(&mut self, value: u32) {
        self.mix(u64::from(value));
    }

    fn write_usize(&mut self, value: usize) {
        self.mix(value as u64);
    }
}

#[cfg(test)]
use super::value::Value;
use super::{Fault, value::Selection};

pub const INPUT_KEYS: usize = 1024;

/// Virtual-key codes that the engine ORs into the any-key slot 0. Every
/// sampled build carries this set in `.rdata` instead of reading the YSCM
/// mapping, so Pause, Print Screen, the separator key and the left/right
/// modifier codes count even though no sample YSCM lists them.
const ANY_KEY_CODES: [u8; 117] = [
    8, 9, 13, 16, 17, 18, 19, 27, 32, 33, 34, 35, 36, 37, 38, 39, 40, 44, 45, 46, 47, 48, 49, 50,
    51, 52, 53, 54, 55, 56, 57, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81,
    82, 83, 84, 85, 86, 87, 88, 89, 90, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107,
    108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126,
    127, 128, 129, 130, 131, 132, 133, 134, 135, 144, 145, 160, 161, 162, 163, 164, 165, 186, 187,
    188, 189, 190, 191, 192, 219, 220, 221, 222, 226,
];

/// Whether the engine's any-key slot 0 is held for this device state.
pub fn any_key(keys: &[bool; INPUT_KEYS]) -> bool {
    ANY_KEY_CODES.iter().any(|&code| keys[usize::from(code)])
}

/// Milliseconds sampled by a real-time host.
#[derive(Clone, Copy, Debug, Default)]
pub struct Time {
    /// Monotonic elapsed time for waits that use a millisecond deadline.
    pub elapsed_ms: i64,
    /// Script game time, excluding a pause while the program was inactive.
    pub game_ms: i64,
    /// The host's system tick count exposed by @1[0].
    pub system_ms: i64,
}

/// Device state at the start of one input round. Keys are indexed by Win32
/// virtual-key code, including mouse buttons. Wheel directions use slots
/// 0x05 and 0x06 in the engine's input table.
pub struct InputFrame {
    pub time: Time,
    /// The active desktop display's available width and height.
    pub display_size: (i64, i64),
    /// Logical X, Y and whether client input is permitted, by window.
    pub cursors: [(i64, i64, bool); 4],
    pub keys: [bool; INPUT_KEYS],
    pub key_pressed: Option<u8>,
    pub mouse_pressed: Option<u8>,
    pub close_requested: bool,
    /// One-based window numbers for the latest native button requests.
    pub maximize_requested: Option<u8>,
    pub minimize_requested: Option<u8>,
}

pub(super) struct Live {
    pub(super) frame: u64,
    pub(super) time: Time,
    pub(super) closed: bool,
    cursors: [(i64, i64, bool); 4],
    keys: [i64; INPUT_KEYS],
    key_down: [bool; INPUT_KEYS],
    key_map: [u8; 256],
    fixed: (u16, u16),
    key_codes: (u16, u16),
    indexed: u16,
    xy: (u16, u16),
    xy_alias: bool,
    display_slot: u16,
    display_size: (i64, i64),
    close_slot: u16,
    close_requested: i64,
    maximize_requested: i64,
    minimize_requested: i64,
    key_pressed: i64,
    mouse_pressed: i64,
}

impl Live {
    pub(super) fn new(version: u32, mut command_tail: &[u8]) -> Result<Self, Fault> {
        let (xy, xy_alias, indexed, fixed, key_codes, display_slot) = match version {
            247 => ((68, 72), false, 77, (80, 206), (408, 533), 53),
            290 => ((70, 74), false, 79, (82, 208), (346, 471), 55),
            500 => ((81, 86), true, 92, (95, 223), (363, 490), 63),
            _ => ((133, 138), true, 144, (147, 275), (415, 542), 115),
        };
        // YSCM stores 37 terminated names before its 256 key indices.
        for _ in 0..37 {
            let end = command_tail
                .iter()
                .position(|&byte| byte == 0)
                .ok_or(Fault::Invalid("messages before the YSCM input map"))?;
            command_tail = &command_tail[end + 1..];
        }
        let key_map = command_tail
            .first_chunk::<256>()
            .copied()
            .ok_or(Fault::Invalid("truncated YSCM input map"))?;
        Ok(Self {
            frame: 0,
            time: Time::default(),
            closed: false,
            cursors: [(0, 0, false); 4],
            keys: [0; INPUT_KEYS],
            key_down: [false; INPUT_KEYS],
            key_map,
            fixed,
            key_codes,
            indexed,
            xy,
            xy_alias,
            display_slot,
            display_size: (0, 0),
            close_slot: display_slot + if matches!(version, 247 | 290) { 3 } else { 4 },
            close_requested: 0,
            maximize_requested: 0,
            minimize_requested: 0,
            key_pressed: 0,
            mouse_pressed: 0,
        })
    }
    pub(super) fn advance(&mut self, mut input: InputFrame) {
        self.frame = self.frame.saturating_add(1);
        self.time = input.time;
        self.display_size = input.display_size;
        self.cursors = input.cursors;
        if let Some(key) = input.key_pressed {
            self.key_pressed = i64::from(key);
        }
        if let Some(mouse) = input.mouse_pressed {
            self.mouse_pressed = i64::from(mouse);
        }
        if input.close_requested {
            self.close_requested = 1;
        }
        if let Some(window) = input.maximize_requested {
            self.maximize_requested = i64::from(window);
        }
        if let Some(window) = input.minimize_requested {
            self.minimize_requested = i64::from(window);
        }
        input.keys[0] = any_key(&input.keys);
        for button in [1, 2, 4] {
            input.keys[button] &=
                self.key_down[button] || input.cursors.iter().any(|point| point.2);
        }
        self.key_down = input.keys;
        for (count, down) in self.keys.iter_mut().zip(input.keys) {
            *count = if down {
                (*count).max(0).saturating_add(1)
            } else {
                (*count).min(0).saturating_sub(1)
            };
        }
    }

    fn key_index(&self, slot: u16, selection: &Selection) -> Option<usize> {
        match selection {
            Selection::Scalar if (self.fixed.0..=self.fixed.1).contains(&slot) => {
                Some(usize::from(self.key_map[usize::from(slot - self.fixed.0)]))
            }
            Selection::Cell(index) if slot == self.indexed => {
                let [index] = index.as_slice() else {
                    return None;
                };
                usize::try_from(*index)
                    .ok()
                    .filter(|&index| (1..self.keys.len()).contains(&index))
            }
            _ => None,
        }
    }

    pub(super) fn read(&self, slot: u16, selection: &Selection) -> Option<i64> {
        if let Some(key) = self.key_index(slot, selection) {
            return Some(self.keys[key]);
        }
        if slot == self.indexed && matches!(selection, Selection::Cell(_)) {
            return Some(0);
        }
        if !matches!(selection, Selection::Scalar) {
            return None;
        }
        if (self.key_codes.0..=self.key_codes.1).contains(&slot) {
            return Some(i64::from(
                self.key_map[usize::from(slot - self.key_codes.0)],
            ));
        }
        if slot == self.close_slot {
            return Some(self.close_requested);
        }
        if self.close_slot == self.display_slot + 4 {
            if slot == self.display_slot + 2 {
                return Some(self.maximize_requested);
            }
            if slot == self.display_slot + 3 {
                return Some(self.minimize_requested);
            }
        }
        if slot == self.display_slot {
            return Some(self.display_size.0);
        }
        if slot == self.display_slot + 1 {
            return Some(self.display_size.1);
        }
        if slot == self.fixed.0 - 2 {
            return Some(self.key_pressed);
        }
        if slot == self.fixed.0 - 1 {
            return Some(self.mouse_pressed);
        }
        let axis = |base| {
            let offset = slot.checked_sub(base)?;
            let window = offset.saturating_sub(u16::from(self.xy_alias));
            self.cursors.get(usize::from(window))
        };
        axis(self.xy.0)
            .map(|p| p.0)
            .or_else(|| axis(self.xy.1).map(|p| p.1))
    }

    #[cfg(test)]
    pub(super) fn write(
        &mut self,
        slot: u16,
        selection: &Selection,
        rules: crate::vm::value::NumericRules,
        value: &Value<'_>,
    ) -> Result<bool, Fault> {
        self.write_integer(slot, selection, || value.int_at(rules))
    }

    pub(super) fn write_integer(
        &mut self,
        slot: u16,
        selection: &Selection,
        value: impl FnOnce() -> Result<i64, Fault>,
    ) -> Result<bool, Fault> {
        if let Some(key) = self.key_index(slot, selection) {
            let value = value()?;
            self.keys[key] = if self.key_down[key] {
                value.max(0)
            } else {
                value.min(0)
            };
            return Ok(true);
        }
        if slot == self.indexed && matches!(selection, Selection::Cell(_)) {
            return Ok(true);
        }
        let target = if !matches!(selection, Selection::Scalar) {
            return Ok(false);
        } else if slot == self.close_slot {
            &mut self.close_requested
        } else if self.close_slot == self.display_slot + 4 && slot == self.display_slot + 2 {
            &mut self.maximize_requested
        } else if self.close_slot == self.display_slot + 4 && slot == self.display_slot + 3 {
            &mut self.minimize_requested
        } else if slot == self.fixed.0 - 2 {
            &mut self.key_pressed
        } else if slot == self.fixed.0 - 1 {
            &mut self.mouse_pressed
        } else {
            return Ok(false);
        };
        *target = value()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(held: &[usize], inside: bool) -> InputFrame {
        let mut keys = [false; INPUT_KEYS];
        for &key in held {
            keys[key] = true;
        }
        InputFrame {
            time: Time::default(),
            display_size: (1920, 1080),
            cursors: [
                (-3, 29, inside),
                (64, 8, false),
                (0, 0, false),
                (0, 0, false),
            ],
            keys,
            key_pressed: None,
            mouse_pressed: None,
            close_requested: false,
            maximize_requested: None,
            minimize_requested: None,
        }
    }

    #[test]
    fn c3_pad_indices_keep_the_same_script_writable_counters() {
        let mut live = Live::new(555, &[0; 37 + 256]).unwrap();
        for key in [0x180, 0x183, 0x1a3, 1023] {
            let cell = Selection::Cell([key].into());
            assert!(
                live.write(
                    144,
                    &cell,
                    crate::vm::value::NumericRules::Legacy,
                    &Value::Integer(-17)
                )
                .unwrap()
            );
            assert_eq!(live.read(144, &cell), Some(-17), "{key}");
        }
        assert_eq!(live.read(144, &Selection::Cell([1024].into())), Some(0));
    }

    #[test]
    fn only_the_later_versions_have_maximize_and_minimize_requests() {
        let scalar = Selection::Scalar;
        for version in [247, 290, 481, 500, 555] {
            let mut live = Live::new(version, &[0; 37 + 256]).unwrap();
            let later = !matches!(version, 247 | 290);
            let request = InputFrame {
                close_requested: true,
                maximize_requested: Some(2),
                minimize_requested: Some(3),
                ..input(&[], false)
            };
            live.advance(request);
            let display = live.display_slot;
            let read = [2, 3, 4].map(|offset| live.read(display + offset, &scalar));
            if later {
                assert_eq!(read, [Some(2), Some(3), Some(1)], "{version}");
            } else {
                assert_eq!(read[1], Some(1), "{version}");
                assert!(![read[0], read[2]].contains(&Some(2)), "{version}");
            }
            let zero = Value::Integer(0);
            let stored = live
                .write(
                    display + 2,
                    &scalar,
                    crate::vm::value::NumericRules::Legacy,
                    &zero,
                )
                .unwrap();
            assert_eq!(stored, later, "{version}");
            if later {
                assert!(
                    live.write(
                        display + 3,
                        &scalar,
                        crate::vm::value::NumericRules::Legacy,
                        &zero
                    )
                    .unwrap()
                );
                let read = [2, 3, 4].map(|offset| live.read(display + offset, &scalar));
                assert_eq!(read, [Some(0), Some(0), Some(1)], "{version}");
            } else {
                assert_eq!(live.maximize_requested, 2, "{version}");
                assert_eq!(live.minimize_requested, 3, "{version}");
            }
        }
    }

    #[test]
    fn fixed_aliases_and_indexed_keys_share_a_signed_frame_count() {
        let mut tail = [0; 37 + 256];
        tail[37..41].fill(1);
        tail[37 + 97] = 13;
        let mut live = Live::new(481, &tail).unwrap();
        let scalar = Selection::Scalar;
        let left_key = Selection::Cell([1].into());
        let indexed_zero = Selection::Cell([0].into());
        live.advance(input(&[1, 13], true));
        assert_eq!(live.read(147, &scalar), Some(1));
        assert_eq!(live.read(150, &scalar), Some(1));
        assert_eq!(live.read(144, &left_key), Some(1));
        assert_eq!(live.read(144, &indexed_zero), Some(0));
        assert_eq!(live.read(275, &scalar), Some(1));
        live.write(
            144,
            &left_key,
            crate::vm::value::NumericRules::Legacy,
            &Value::Integer(7),
        )
        .unwrap();
        live.advance(input(&[1], false));
        assert_eq!(live.read(147, &scalar), Some(8));
        assert_eq!(live.read(275, &scalar), Some(-1));
        live.write(
            147,
            &scalar,
            crate::vm::value::NumericRules::Legacy,
            &Value::Integer(-5),
        )
        .unwrap();
        assert_eq!(live.read(147, &scalar), Some(0));
        live.advance(input(&[], false));
        live.advance(input(&[1], false));
        assert_eq!(live.read(147, &scalar), Some(-2));
    }

    #[test]
    fn any_key_slot_uses_the_engine_table_instead_of_the_yscm_mapping() {
        // This mapping lists Enter and the left Windows key. Every fixed slot
        // that maps to code zero reads the any-key counter.
        let mut tail = [0; 37 + 256];
        tail[37 + 1] = 13;
        tail[37 + 2] = 0x5b;
        let mut live = Live::new(290, &tail).unwrap();
        let any = Selection::Scalar;
        // Pause, Home and the left Shift code are in the engine table only.
        for (held, count) in [(19, 1), (36, 2), (0xa0, 3), (0x5b, -1), (13, 1)] {
            live.advance(input(&[held], false));
            assert_eq!(live.read(82, &any), Some(count), "{held}");
        }
    }

    #[test]
    fn any_key_slot_counts_exactly_the_engine_codes() {
        // Every pinned build uses this set: Four-leaf as a 256-byte mask at
        // 0x475100, the others as a 117-byte list.
        let expected: Vec<usize> = [
            8..=9,
            13..=13,
            16..=19,
            27..=27,
            32..=40,
            44..=57,
            65..=90,
            96..=135,
            144..=145,
            160..=165,
            186..=192,
            219..=222,
            226..=226,
        ]
        .into_iter()
        .flatten()
        .collect();
        assert_eq!(expected.len(), 117);
        let counted: Vec<usize> = (0..INPUT_KEYS)
            .filter(|&code| {
                let mut keys = [false; INPUT_KEYS];
                keys[code] = true;
                any_key(&keys)
            })
            .collect();
        assert_eq!(counted, expected);
    }

    #[test]
    fn pointer_aliases_and_message_latches_follow_the_script_slots() {
        let mut live = Live::new(555, &[0; 37 + 256]).unwrap();
        let mut first = input(&[], true);
        first.key_pressed = Some(13);
        first.mouse_pressed = Some(4);
        first.close_requested = true;
        first.maximize_requested = Some(1);
        first.minimize_requested = Some(3);
        live.advance(first);
        live.advance(input(&[], true));
        let scalar = Selection::Scalar;
        assert_eq!(live.read(115, &scalar), Some(1920));
        assert_eq!(live.read(116, &scalar), Some(1080));
        assert_eq!(live.read(133, &scalar), Some(-3));
        assert_eq!(live.read(134, &scalar), Some(-3));
        assert_eq!(live.read(135, &scalar), Some(64));
        assert_eq!(live.read(140, &scalar), Some(8));
        for (slot, value) in [(117, 1), (118, 3), (119, 1), (145, 13), (146, 4)] {
            assert_eq!(live.read(slot, &scalar), Some(value));
            live.write(
                slot,
                &scalar,
                crate::vm::value::NumericRules::Legacy,
                &Value::Integer(0),
            )
            .unwrap();
            assert_eq!(live.read(slot, &scalar), Some(0));
        }
    }

    #[test]
    fn live_input_requires_the_command_table_mapping() {
        assert!(Live::new(247, &[]).is_err());
        assert!(Live::new(247, &[0; 37 + 255]).is_err());
    }

    #[test]
    fn key_number_constants_index_the_same_counters_as_fixed_aliases() {
        let mut tail = [0; 37 + 256];
        tail[37] = 1;
        tail[37 + 97] = 13;
        for (version, first, indexed, fixed) in [
            (247, 408, 77, 80),
            (290, 346, 79, 82),
            (481, 415, 144, 147),
            (500, 363, 92, 95),
            (555, 415, 144, 147),
        ] {
            let mut live = Live::new(version, &tail).unwrap();
            let scalar = Selection::Scalar;
            assert_eq!(live.read(first, &scalar), Some(1));
            let enter = live.read(first + 97, &scalar).unwrap();
            assert_eq!(enter, 13);
            live.advance(input(&[1, 13], true));
            live.advance(input(&[1, 13], true));
            assert_eq!(live.read(first, &scalar), Some(1));
            assert_eq!(
                live.read(indexed, &Selection::Cell([enter].into())),
                Some(2)
            );
            assert_eq!(live.read(fixed + 97, &scalar), Some(2));
        }
    }
}

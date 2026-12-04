use super::Time;

pub(super) struct Clocks {
    pub(super) enabled: bool,
    paused_ms: i64,
    extended: bool,
    running: [bool; 4],
    bases: [u32; 4],
    stopped: [u32; 4],
    inactive_ms: u32,
}

impl Clocks {
    pub(super) fn new(version: u32) -> Self {
        Self {
            enabled: false,
            paused_ms: 0,
            extended: matches!(version, 481 | 500 | 555),
            running: [true; 4],
            bases: [0; 4],
            stopped: [0; 4],
            inactive_ms: 0,
        }
    }

    pub(super) fn set(&mut self, values: [Option<i64>; 4], now: i64) {
        if !self.extended {
            return;
        }
        let now = now as u32;
        for (index, value) in values.into_iter().enumerate() {
            let Some(value) = value.map(|value| value as u8).filter(|&value| value <= 1) else {
                continue;
            };
            let running = value == 1;
            if self.running[index] == running {
                continue;
            }
            self.running[index] = running;
            if running {
                // Every native resume adjusts the first base, including 2..4.
                self.bases[0] = self.bases[0].wrapping_add(now.wrapping_sub(self.stopped[index]));
                self.stopped[index] = 0;
            } else {
                self.stopped[index] = now;
            }
        }
    }

    fn compensate(&mut self, duration: u32) {
        for (base, running) in self.bases.iter_mut().zip(self.running) {
            if running {
                *base = base.wrapping_add(duration);
            }
        }
    }

    pub(super) fn sample(&mut self, mut time: Time, caption_ms: u32) -> Time {
        if self.extended {
            let inactive_ms = time.elapsed_ms.wrapping_sub(time.game_ms) as u32;
            self.compensate(inactive_ms.wrapping_sub(self.inactive_ms));
            self.inactive_ms = inactive_ms;
            if self.enabled {
                self.compensate(caption_ms);
            }
        }
        if self.enabled {
            self.paused_ms = self.paused_ms.saturating_add(i64::from(caption_ms));
        }
        time.game_ms = time.game_ms.saturating_sub(self.paused_ms);
        time
    }

    pub(super) fn read(&self, index: usize, now: i64) -> i64 {
        if index != 0 && !self.extended {
            return 0;
        }
        let now = if self.running[index] {
            now as u32
        } else {
            self.stopped[index]
        };
        i64::from(now.wrapping_sub(self.bases[index]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_pause_is_removed_once_from_game_time_and_not_from_deadlines() {
        let mut clock = Clocks::new(555);
        clock.enabled = true;
        let time = |elapsed, game, system| Time {
            elapsed_ms: elapsed,
            game_ms: game,
            system_ms: system,
        };
        let first = clock.sample(time(201, 151, 0xffff_fff0), 45);
        assert_eq!(
            (first.elapsed_ms, first.game_ms, first.system_ms),
            (201, 106, 0xffff_fff0)
        );
        let second = clock.sample(time(223, 173, 6), 0);
        assert_eq!(
            (second.elapsed_ms, second.game_ms, second.system_ms),
            (223, 128, 6)
        );
        assert_eq!(clock.sample(time(270, 220, 53), 13).game_ms, 162);
        clock.enabled = false;
        assert_eq!(clock.sample(time(280, 230, 63), 4).game_ms, 172);
    }

    #[test]
    fn timer_sequences_match_native_pause_compensation_and_wrap() {
        // Fixed outputs from the pinned 500, 481 and older and newer 555 builds.
        let cases = [
            (0i64, [None, None, None, None], 0, [0, 0, 0, 0]),
            (16i64, [None, None, None, None], 0, [16, 16, 16, 16]),
            (16i64, [None, Some(0), None, None], 0, [16, 16, 16, 16]),
            (32i64, [None, None, None, None], 0, [32, 16, 32, 32]),
            (
                32i64,
                [None, Some(2), Some(-1), Some(256)],
                0,
                [32, 16, 32, 32],
            ),
            (48i64, [None, None, None, None], 0, [48, 16, 48, 32]),
            (48i64, [None, Some(257), None, None], 0, [16, 48, 48, 32]),
            (64i64, [None, None, None, None], 0, [32, 64, 64, 32]),
            (
                64i64,
                [Some(0), Some(0), Some(0), Some(0)],
                0,
                [32, 64, 64, 32],
            ),
            (
                80i64,
                [Some(0), Some(0), Some(0), Some(0)],
                0,
                [32, 64, 64, 32],
            ),
            (96i64, [None, None, None, None], 7, [32, 64, 64, 32]),
            (
                112i64,
                [None, None, Some(1), None],
                0,
                [4294967280, 64, 112, 32],
            ),
            (
                128i64,
                [Some(1), None, None, Some(1)],
                0,
                [4294967184, 64, 128, 128],
            ),
            (
                144i64,
                [None, Some(1), None, None],
                0,
                [4294967120, 144, 144, 144],
            ),
            (
                160i64,
                [None, None, None, None],
                11,
                [4294967125, 149, 149, 149],
            ),
            (
                176i64,
                [None, None, Some(0), None],
                0,
                [4294967141, 165, 165, 165],
            ),
            (
                192i64,
                [None, None, None, None],
                13,
                [4294967144, 168, 165, 168],
            ),
            (
                208i64,
                [None, None, Some(1), None],
                0,
                [4294967128, 184, 197, 184],
            ),
            (
                224i64,
                [None, None, None, None],
                0,
                [4294967144, 200, 213, 200],
            ),
            (
                4294967280i64,
                [Some(0), None, Some(0), None],
                0,
                [4294966904, 4294967256, 4294967269, 4294967256],
            ),
            (
                4294967304i64,
                [None, None, None, None],
                0,
                [4294966904, 4294967280, 4294967269, 4294967280],
            ),
            (
                4294967320i64,
                [Some(1), None, Some(1), None],
                0,
                [4294966864, 0, 13, 0],
            ),
            (
                4294967336i64,
                [None, None, None, None],
                0,
                [4294966880, 16, 29, 16],
            ),
        ];
        for version in [247, 290, 500, 481, 555] {
            let mut clocks = Clocks::new(version);
            clocks.enabled = true;
            for (now, values, caption, modern) in cases {
                clocks.set(values, now);
                clocks.sample(
                    Time {
                        elapsed_ms: now,
                        game_ms: now,
                        system_ms: 0,
                    },
                    caption,
                );
                let expected = if matches!(version, 247 | 290) {
                    [now as u32, 0, 0, 0]
                } else {
                    modern
                };
                let got = std::array::from_fn(|index| clocks.read(index, now) as u32);
                assert_eq!(got, expected, "{version} {now} {values:?} {caption}");
            }
            assert_eq!(clocks.stopped, [0; 4], "resume clears every saved tick");
            let reset = Clocks::new(version);
            assert_eq!(
                std::array::from_fn::<_, 4, _>(|index| reset.read(index, 23)),
                if matches!(version, 247 | 290) {
                    [23, 0, 0, 0]
                } else {
                    [23; 4]
                }
            );
        }
    }

    #[test]
    fn inactive_intervals_only_move_running_timer_bases() {
        for version in [247, 290, 500, 481, 555] {
            let mut clocks = Clocks::new(version);
            clocks.sample(
                Time {
                    elapsed_ms: 10,
                    game_ms: 10,
                    system_ms: 90,
                },
                0,
            );
            clocks.set([None, Some(0), None, None], 10);
            let first = Time {
                elapsed_ms: 100,
                game_ms: 30,
                system_ms: 180,
            };
            clocks.sample(first, 0);
            clocks.sample(first, 0);
            let got = std::array::from_fn::<_, 4, _>(|index| clocks.read(index, 100));
            assert_eq!(
                got,
                if matches!(version, 247 | 290) {
                    [100, 0, 0, 0]
                } else {
                    [30, 10, 30, 30]
                }
            );
            clocks.set([None, Some(1), None, None], 100);
            let got = std::array::from_fn::<_, 4, _>(|index| clocks.read(index, 100));
            assert_eq!(
                got,
                if matches!(version, 247 | 290) {
                    [100, 0, 0, 0]
                } else {
                    [4294967236, 100, 30, 30]
                }
            );
        }
    }
}

#[cfg(any(windows, test))]
use std::collections::VecDeque;
#[cfg(any(windows, test))]
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredInput {
    Key {
        key: u8,
        down: bool,
    },
    Button {
        button: u8,
        point: (i32, i32),
        down: bool,
    },
    Move((i32, i32)),
    Wheel {
        delta: i16,
        point: (i32, i32),
    },
    FocusLost,
    ButtonsReleased,
}
impl DeferredInput {
    pub fn pressed_key(self) -> Option<u8> {
        match self {
            Self::Key { key, down: true } => Some(key),
            _ => None,
        }
    }
    pub fn pressed_button(self) -> Option<u8> {
        match self {
            Self::Button {
                button, down: true, ..
            } => Some(button),
            _ => None,
        }
    }
    pub fn point(self) -> Option<(i32, i32)> {
        match self {
            Self::Button { point, .. } | Self::Move(point) | Self::Wheel { point, .. } => {
                Some(point)
            }
            _ => None,
        }
    }
}
pub struct DeferredState {
    pub keys: [bool; 256],
    pub positions: [Option<(i32, i32)>; 4],
}
impl Default for DeferredState {
    fn default() -> Self {
        Self {
            keys: [false; 256],
            positions: [None; 4],
        }
    }
}
impl DeferredState {
    pub fn apply(&mut self, window: usize, input: DeferredInput) {
        self.keys[5..8].fill(false);
        if let (Some(point), Some(slot)) = (input.point(), self.positions.get_mut(window)) {
            *slot = Some(point);
        }
        match input {
            DeferredInput::Key { key, down } => self.keys[usize::from(key)] = down,
            DeferredInput::Button { button, down, .. } => self.keys[usize::from(button)] = down,
            DeferredInput::Move(_) => self.keys[7] = true,
            DeferredInput::Wheel { delta, .. } => {
                self.keys[5] = delta > 0;
                self.keys[6] = delta < 0;
            }
            DeferredInput::FocusLost => self.keys.fill(false),
            DeferredInput::ButtonsReleased => {
                for button in [1, 2, 4] {
                    self.keys[button] = false;
                }
            }
        }
    }
}
#[derive(Default)]
#[cfg(any(windows, test))]
pub(crate) struct Backlog {
    active: bool,
    entries: VecDeque<(u64, DeferredInput)>,
    failed: bool,
}
#[cfg(any(windows, test))]
impl Backlog {
    pub fn active(&mut self, active: bool) {
        self.active = active;
    }
    pub fn push(&mut self, input: DeferredInput) -> bool {
        if !self.active && self.entries.is_empty() {
            return false;
        }
        // A moving mouse adds entries faster than a frame takes them.
        if let (DeferredInput::Move(_), Some((_, last @ DeferredInput::Move(_)))) =
            (input, self.entries.back_mut())
        {
            *last = input;
            return true;
        }
        if self.entries.len() == 65_536 || self.entries.try_reserve(1).is_err() {
            self.failed = true;
            return true;
        }
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        self.entries
            .push_back((SEQUENCE.fetch_add(1, Ordering::Relaxed), input));
        true
    }
    pub fn sequence(&self) -> Option<u64> {
        self.entries.front().map(|e| e.0)
    }
    pub fn failed(&self) -> bool {
        self.failed
    }
    pub fn take(&mut self) -> Option<DeferredInput> {
        self.entries.pop_front().map(|e| e.1)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_unanswered_open_has_a_bounded_input_backlog() {
        let mut backlog = Backlog::default();
        backlog.active(true);
        let key = |down| DeferredInput::Key { key: 65, down };
        for n in 0..65536 {
            assert!(backlog.push(key(n % 2 == 0)));
        }
        assert!(!backlog.failed());
        assert!(backlog.push(key(true)));
        assert!(backlog.failed());
        assert_eq!(backlog.entries.len(), 65536);
    }
    #[test]
    fn a_moving_mouse_neither_fills_the_backlog_nor_keeps_it_from_draining() {
        let mut backlog = Backlog::default();
        backlog.active(true);
        for x in 0..100_000 {
            assert!(backlog.push(DeferredInput::Move((x, 1))));
        }
        let down = DeferredInput::Button {
            button: 1,
            point: (5, 5),
            down: true,
        };
        backlog.push(down);
        for x in 0..1000 {
            backlog.push(DeferredInput::Move((x, 2)));
        }
        backlog.active(false);
        assert_eq!(backlog.take(), Some(DeferredInput::Move((99_999, 1))));
        assert_eq!(backlog.take(), Some(down));
        // Every frame sees at least one more move while the mouse goes on.
        assert!(backlog.push(DeferredInput::Move((1000, 2))));
        assert_eq!(backlog.take(), Some(DeferredInput::Move((1000, 2))));
        assert!(!backlog.push(DeferredInput::Move((1001, 2))));
        assert!(!backlog.failed());
    }

    #[test]
    fn movie_wait_input_keeps_cross_window_order_and_new_input_follows_the_backlog() {
        let (mut a, mut b) = (Backlog::default(), Backlog::default());
        a.active(true);
        b.active(true);
        let click = DeferredInput::Button {
            button: 1,
            point: (-2, 37),
            down: true,
        };
        assert!(a.push(DeferredInput::Key {
            key: 65,
            down: true
        }));
        assert!(b.push(click));
        assert!(a.push(DeferredInput::Key {
            key: 66,
            down: true
        }));
        a.active(false);
        b.active(false);
        assert!(a.push(DeferredInput::Key {
            key: 67,
            down: true
        }));
        assert!(a.sequence() < b.sequence());
        assert_eq!(
            a.take(),
            Some(DeferredInput::Key {
                key: 65,
                down: true
            })
        );
        assert!(b.sequence() < a.sequence());
        assert_eq!(b.take(), Some(click));
        assert_eq!(
            a.take(),
            Some(DeferredInput::Key {
                key: 66,
                down: true
            })
        );
        assert_eq!(
            a.take(),
            Some(DeferredInput::Key {
                key: 67,
                down: true
            })
        );
        assert!(!a.push(DeferredInput::Key {
            key: 68,
            down: true
        }));
    }

    #[test]
    fn deferred_input_replays_holds_releases_wheel_motion_and_focus_in_order() {
        let mut state = DeferredState::default();
        state.apply(
            0,
            DeferredInput::Key {
                key: 65,
                down: true,
            },
        );
        state.apply(
            0,
            DeferredInput::Button {
                button: 1,
                point: (12, 23),
                down: true,
            },
        );
        state.apply(1, DeferredInput::Move((45, 67)));
        assert!(state.keys[65] && state.keys[1] && state.keys[7]);
        assert_eq!(
            state.positions,
            [Some((12, 23)), Some((45, 67)), None, None]
        );
        state.apply(
            0,
            DeferredInput::Wheel {
                delta: 120,
                point: (14, 24),
            },
        );
        assert!(state.keys[5] && !state.keys[6] && !state.keys[7]);
        state.apply(
            0,
            DeferredInput::Wheel {
                delta: -120,
                point: (14, 24),
            },
        );
        assert!(!state.keys[5] && state.keys[6]);
        state.apply(
            0,
            DeferredInput::Key {
                key: 65,
                down: false,
            },
        );
        assert!(!state.keys[65] && state.keys[1] && !state.keys[6]);
        state.apply(
            0,
            DeferredInput::Button {
                button: 1,
                point: (14, 24),
                down: false,
            },
        );
        assert!(!state.keys[1]);
        state.apply(1, DeferredInput::FocusLost);
        assert!(state.keys.iter().all(|key| !key));
    }
}

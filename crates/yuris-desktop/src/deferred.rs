use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredInput {
    Key(u8),
    Button { button: u8, point: (i32, i32) },
}
#[derive(Default)]
pub(crate) struct Backlog {
    active: bool,
    entries: VecDeque<(u64, DeferredInput)>,
}
impl Backlog {
    pub fn active(&mut self, active: bool) {
        self.active = active;
    }
    pub fn push(&mut self, input: DeferredInput) -> bool {
        if !self.active && self.entries.is_empty() {
            return false;
        }
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        self.entries
            .push_back((SEQUENCE.fetch_add(1, Ordering::Relaxed), input));
        true
    }
    pub fn sequence(&self) -> Option<u64> {
        self.entries.front().map(|e| e.0)
    }
    pub fn take(&mut self) -> Option<DeferredInput> {
        self.entries.pop_front().map(|e| e.1)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn movie_wait_input_keeps_cross_window_order_and_new_input_follows_the_backlog() {
        let (mut a, mut b) = (Backlog::default(), Backlog::default());
        a.active(true);
        b.active(true);
        let click = DeferredInput::Button {
            button: 1,
            point: (-2, 37),
        };
        assert!(a.push(DeferredInput::Key(65)));
        assert!(b.push(click));
        assert!(a.push(DeferredInput::Key(66)));
        a.active(false);
        b.active(false);
        assert!(a.push(DeferredInput::Key(67)));
        assert!(a.sequence() < b.sequence());
        assert_eq!(a.take(), Some(DeferredInput::Key(65)));
        assert!(b.sequence() < a.sequence());
        assert_eq!(b.take(), Some(click));
        assert_eq!(a.take(), Some(DeferredInput::Key(66)));
        assert_eq!(a.take(), Some(DeferredInput::Key(67)));
        assert!(!a.push(DeferredInput::Key(68)));
    }
}

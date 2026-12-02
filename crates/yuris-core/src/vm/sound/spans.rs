use std::collections::VecDeque;

use super::super::Fault;

#[derive(Clone, Copy, PartialEq)]
struct Part {
    source: Option<i64>,
    length: i64,
}

#[derive(Clone, PartialEq)]
struct Span {
    offset: i64,
    part: Part,
}

pub(super) struct Ring(Vec<Span>);

/// Source-byte intervals only. PCM remains owned by the host.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Window {
    pending: VecDeque<Part>,
    pending_bytes: i64,
    ring: Vec<Span>,
}

impl Window {
    pub(super) fn snapshot_ring(&self) -> Result<Ring, Fault> {
        let mut spans = Vec::new();
        spans
            .try_reserve_exact(self.ring.len())
            .map_err(Fault::Allocation)?;
        spans.extend(self.ring.iter().cloned());
        Ok(Ring(spans))
    }

    pub(super) fn restore_ring(&mut self, ring: Ring) {
        self.ring = ring.0;
    }

    pub(super) fn clear(&mut self) {
        self.forget_pending();
        self.ring.clear();
    }

    pub(super) fn forget_pending(&mut self) {
        self.pending.clear();
        self.pending_bytes = 0;
    }

    pub(super) fn pending_bytes(&self) -> i64 {
        self.pending_bytes
    }

    pub(super) fn push(&mut self, source: Option<i64>, length: i64) -> Result<(), Fault> {
        if length < 0 {
            return Err(Fault::Invalid("negative sound PCM span"));
        }
        if length == 0 {
            return Ok(());
        }
        self.pending_bytes = self
            .pending_bytes
            .checked_add(length)
            .ok_or(Fault::Invalid("sound PCM span length"))?;
        if let Some(previous) = self.pending.back_mut() {
            let contiguous = match (previous.source, source) {
                (None, None) => true,
                (Some(previous_source), Some(source)) => {
                    previous_source.checked_add(previous.length) == Some(source)
                }
                _ => false,
            };
            if contiguous {
                previous.length += length;
                return Ok(());
            }
        }
        self.pending.try_reserve(1).map_err(Fault::Allocation)?;
        self.pending.push_back(Part { source, length });
        Ok(())
    }

    pub(super) fn copy_half(&mut self, offset: i64, length: i64) -> Result<(), Fault> {
        if length < 0 || length > self.pending_bytes {
            return Err(Fault::Invalid("sound PCM half extent"));
        }
        let end = offset
            .checked_add(length)
            .ok_or(Fault::Invalid("sound PCM half extent"))?;
        self.ring
            .retain(|span| span.offset >= end || span.offset + span.part.length <= offset);
        let mut position = offset;
        while position < end {
            let part = self
                .pending
                .pop_front()
                .ok_or(Fault::Invalid("sound PCM pending span"))?;
            let take = part.length.min(end - position);
            self.ring.try_reserve(1).map_err(Fault::Allocation)?;
            self.ring.push(Span {
                offset: position,
                part: Part {
                    source: part.source,
                    length: take,
                },
            });
            position += take;
            self.pending_bytes -= take;
            if take < part.length {
                self.pending.push_front(Part {
                    source: part.source.map(|source| source + take),
                    length: part.length - take,
                });
            }
        }
        Ok(())
    }

    pub(super) fn source_at(&self, byte: i64) -> Option<Option<i64>> {
        let span = self
            .ring
            .iter()
            .find(|span| byte >= span.offset && byte < span.offset + span.part.length)?;
        Some(span.part.source.map(|source| source + byte - span.offset))
    }

    pub(super) fn visit(
        &self,
        offset: i64,
        length: i64,
        mut visit: impl FnMut(u64, Option<u64>, u64) -> Result<(), Fault>,
    ) -> Result<(), Fault> {
        let end = offset
            .checked_add(length)
            .ok_or(Fault::Invalid("sound PCM output extent"))?;
        for span in &self.ring {
            let first = offset.max(span.offset);
            let last = end.min(span.offset + span.part.length);
            if first < last {
                visit(
                    first as u64,
                    span.part
                        .source
                        .map(|source| (source + first - span.offset) as u64),
                    (last - first) as u64,
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_ring_copy_keeps_native_overshoot_and_the_other_half() {
        let mut window = Window::default();
        window.push(Some(68), 1296).unwrap();
        window.push(Some(292), 1072).unwrap();
        window.copy_half(0, 2000).unwrap();
        assert_eq!(window.pending_bytes(), 368);
        for (position, source) in [(0, 68), (1295, 1363), (1296, 292), (1999, 995)] {
            assert_eq!(window.source_at(position), Some(Some(source)));
        }
        assert_eq!(window.source_at(2000), None);
        window.push(None, 1632).unwrap();
        window.copy_half(2000, 2000).unwrap();
        assert_eq!(window.pending_bytes(), 0);
        assert_eq!(window.source_at(2000), Some(Some(996)));
        assert_eq!(window.source_at(2367), Some(Some(1363)));
        assert_eq!(window.source_at(2368), Some(None));
        window.push(Some(0), 2000).unwrap();
        window.copy_half(0, 2000).unwrap();
        assert_eq!(window.source_at(1999), Some(Some(1999)));
        assert_eq!(window.source_at(2000), Some(Some(996)));
    }
}

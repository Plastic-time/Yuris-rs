use super::Fault;
use super::position::{IfRecord, LoopRecord};

const NEST_LIMIT: usize = 64;

#[derive(Clone, Copy)]
struct Conditional {
    start: usize,
    end: usize,
    loop_depth: usize,
}

struct Loop {
    start: usize,
    end: usize,
    count: i64,
    iteration: i64,
    if_depth: usize,
}

#[derive(Default)]
pub(super) struct Blocks {
    conditions: Vec<Conditional>,
    loops: Vec<Loop>,
}

impl Blocks {
    /// The running IFs and LOOPs.
    pub(super) fn depths(&self) -> (usize, usize) {
        (self.conditions.len(), self.loops.len())
    }

    pub(super) fn enter_if(&mut self, start: usize, end: usize) -> Result<(), Fault> {
        if start >= end {
            return Err(Fault::Invalid("IF target order"));
        }
        push(
            &mut self.conditions,
            Conditional {
                start,
                end,
                loop_depth: self.loops.len(),
            },
        )
    }

    pub(super) fn if_end(&self) -> Result<usize, Fault> {
        self.conditions
            .last()
            .map(|branch| branch.end)
            .ok_or(Fault::Invalid("IF nesting"))
    }

    pub(super) fn leave_if(&mut self, index: usize) -> Result<(), Fault> {
        if self.if_end()? != index {
            return Err(Fault::Invalid("IFEND address"));
        }
        self.conditions.pop();
        Ok(())
    }

    pub(super) fn route_if(&mut self, level: i64, restart: bool) -> Result<usize, Fault> {
        let index = nesting_index(&self.conditions, level)?;
        let branch = self.conditions[index];
        self.conditions.truncate(index + usize::from(!restart));
        Ok(if restart { branch.start } else { branch.end })
    }

    /// Whether [`Blocks::enter_loop`] accepts a loop at these instructions.
    pub(super) fn can_enter(&self, start: usize, end: usize) -> bool {
        start < end && self.loops.len() < NEST_LIMIT
    }

    pub(super) fn enter_loop(
        &mut self,
        start: usize,
        end: usize,
        count: i64,
    ) -> Result<usize, Fault> {
        if start >= end || count < -1 {
            return Err(Fault::Invalid("LOOP range or count"));
        }
        if count == 0 {
            return Ok(end + 1);
        }
        push(
            &mut self.loops,
            Loop {
                start,
                end,
                count,
                iteration: 1,
                if_depth: self.conditions.len(),
            },
        )?;
        Ok(start + 1)
    }

    pub(super) fn next_iteration(&mut self, end: usize) -> Result<usize, Fault> {
        let running = self
            .loops
            .last_mut()
            .filter(|running| running.end == end)
            .ok_or(Fault::Invalid("LOOPEND address"))?;
        if running.count == -1 || running.iteration < running.count {
            running.iteration = running
                .iteration
                .checked_add(1)
                .ok_or(Fault::Invalid("loop counter"))?;
            Ok(running.start + 1)
        } else {
            self.loops.pop();
            Ok(end + 1)
        }
    }

    /// The start of the running loop that ends at `end`, if it never counts
    /// down.
    pub(super) fn endless(&self, end: usize) -> Option<usize> {
        self.loops
            .last()
            .filter(|running| running.end == end && running.count == -1)
            .map(|running| running.start)
    }

    /// The turns the running loop from `start` to `end` has left after the
    /// current one, if it counts down.
    pub(super) fn turns_left(&self, start: usize, end: usize) -> Option<i64> {
        self.loops
            .last()
            .filter(|running| (running.start, running.end) == (start, end) && running.count > 0)
            .map(|running| running.count - running.iteration)
    }

    /// Whether [`Blocks::pass`] can add `turns` to an endless loop's counter.
    pub(super) fn can_pass(&self, start: usize, end: usize, turns: i64) -> bool {
        self.endless(end) == Some(start)
            && self
                .loops
                .last()
                .is_some_and(|running| running.iteration.checked_add(turns).is_some())
    }

    /// Counts turns that changed nothing else in the running loop.
    pub(super) fn pass(&mut self, turns: i64) {
        if let Some(running) = self.loops.last_mut() {
            running.iteration += turns;
        }
    }

    pub(super) fn route_loop(&mut self, level: i64, restart: bool) -> Result<usize, Fault> {
        let index = nesting_index(&self.loops, level)?;
        let end = self.loops[index].end;
        self.loops.truncate(index + usize::from(restart));
        if restart {
            self.next_iteration(end)
        } else {
            Ok(end + 1)
        }
    }

    pub(super) fn leave_exited(&mut self, next: usize) {
        while self
            .conditions
            .last()
            .is_some_and(|b| next <= b.start || next > b.end)
        {
            self.conditions.pop();
        }
        while self
            .loops
            .last()
            .is_some_and(|b| next <= b.start || next > b.end)
        {
            self.loops.pop();
        }
    }

    pub(super) fn for_jump(&mut self, same_script: bool, conditional: u8, loops: u8) {
        if same_script {
            self.conditions.truncate(usize::from(conditional));
            self.loops.truncate(usize::from(loops));
        } else {
            self.conditions.clear();
            self.loops.clear();
        }
    }

    pub(super) fn loop_counter(&self) -> i64 {
        self.loops.last().map_or(0, |frame| frame.iteration)
    }

    pub(super) fn save(
        &self,
        conditions: &mut Vec<IfRecord>,
        loops: &mut Vec<LoopRecord>,
        address: impl Fn(usize) -> Result<u32, Fault>,
    ) -> Result<(), Fault> {
        let if_base = conditions.len();
        let loop_base = loops.len();
        for branch in &self.conditions {
            conditions.push(IfRecord {
                state: u8::try_from(loop_base + branch.loop_depth)
                    .map_err(|_| Fault::Invalid("saved IF loop depth"))?,
                start: address(branch.start)?,
                end: address(branch.end)?,
            });
        }
        for running in &self.loops {
            loops.push(LoopRecord {
                state: u8::try_from(if_base + running.if_depth)
                    .map_err(|_| Fault::Invalid("saved LOOP IF depth"))?,
                start: address(running.start + 1)?,
                end: address(running.end)?,
                count: running.count,
                iteration: running.iteration,
            });
        }
        Ok(())
    }

    pub(super) fn restore(
        conditions: &[IfRecord],
        loops: &[LoopRecord],
        if_base: usize,
        loop_base: usize,
        index: impl Fn(u32) -> Result<usize, Fault>,
    ) -> Result<Self, Fault> {
        let mut blocks = Self::default();
        for branch in conditions {
            let start = index(branch.start)?;
            let end = index(branch.end)?;
            let loop_depth = usize::from(branch.state)
                .checked_sub(loop_base)
                .filter(|&depth| depth <= loops.len())
                .ok_or(Fault::Invalid("saved IF loop depth"))?;
            if start >= end {
                return Err(Fault::Invalid("saved IF target order"));
            }
            push(
                &mut blocks.conditions,
                Conditional {
                    start,
                    end,
                    loop_depth,
                },
            )?;
        }
        for running in loops {
            let start = index(running.start)?
                .checked_sub(1)
                .ok_or(Fault::Invalid("saved LOOP body address"))?;
            let end = index(running.end)?;
            let if_depth = usize::from(running.state)
                .checked_sub(if_base)
                .filter(|&depth| depth <= conditions.len())
                .ok_or(Fault::Invalid("saved LOOP IF depth"))?;
            if start >= end {
                return Err(Fault::Invalid("saved LOOP range"));
            }
            push(
                &mut blocks.loops,
                Loop {
                    start,
                    end,
                    count: running.count,
                    iteration: running.iteration,
                    if_depth,
                },
            )?;
        }
        Ok(blocks)
    }
}

fn push<T>(stack: &mut Vec<T>, entry: T) -> Result<(), Fault> {
    if stack.len() == NEST_LIMIT {
        return Err(Fault::Invalid("control nesting exceeds 64"));
    }
    stack.try_reserve(1).map_err(Fault::Allocation)?;
    stack.push(entry);
    Ok(())
}

fn nesting_index<T>(stack: &[T], level: i64) -> Result<usize, Fault> {
    let level = usize::try_from(level)
        .ok()
        .filter(|&level| level > 0)
        .ok_or(Fault::Invalid("control level"))?;
    stack
        .len()
        .checked_sub(level)
        .ok_or(Fault::Invalid("control level"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_blocks_keep_cross_stack_depths_and_only_minus_one_repeats_forever() {
        let branch = IfRecord {
            state: 2,
            start: 11,
            end: 19,
        };
        let running = LoopRecord {
            state: 4,
            start: 13,
            end: 18,
            iteration: 2,
            count: 3,
        };
        let index = |address| Ok(address as usize);
        let mut blocks = Blocks::restore(
            std::slice::from_ref(&branch),
            std::slice::from_ref(&running),
            3,
            2,
            index,
        )
        .unwrap();
        assert_eq!(blocks.next_iteration(18).unwrap(), 13);
        assert_eq!(blocks.loop_counter(), 3);
        assert_eq!(blocks.next_iteration(18).unwrap(), 19);
        for count in [-3, 0] {
            let mut saved = running.clone();
            saved.count = count;
            let mut blocks =
                Blocks::restore(std::slice::from_ref(&branch), &[saved], 3, 2, index).unwrap();
            assert_eq!(blocks.next_iteration(18).unwrap(), 19);
        }
        let mut invalid = branch.clone();
        invalid.state = 1;
        assert!(Blocks::restore(&[invalid], std::slice::from_ref(&running), 3, 2, index).is_err());
        let mut invalid = running;
        invalid.state = 5;
        assert!(Blocks::restore(&[branch], &[invalid], 3, 2, index).is_err());
    }

    #[test]
    fn loop_control_advances_a_one_based_counter() {
        let mut blocks = Blocks::default();
        assert_eq!(blocks.enter_loop(1, 8, 0).unwrap(), 9);
        assert_eq!(blocks.enter_loop(1, 8, 2).unwrap(), 2);
        assert_eq!(blocks.loop_counter(), 1);
        assert_eq!(blocks.route_loop(1, true).unwrap(), 2);
        assert_eq!(blocks.loop_counter(), 2);
        assert_eq!(blocks.next_iteration(8).unwrap(), 9);
        assert_eq!(blocks.loop_counter(), 0);
    }

    #[test]
    fn returning_to_an_outer_if_removes_inner_frames() {
        let mut blocks = Blocks::default();
        blocks.enter_if(3, 10).unwrap();
        blocks.enter_if(5, 8).unwrap();
        assert_eq!(blocks.route_if(2, false).unwrap(), 10);
        blocks.leave_if(10).unwrap();
        assert!(blocks.if_end().is_err());
    }
}

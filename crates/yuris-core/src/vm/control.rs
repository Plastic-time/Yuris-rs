use super::Fault;

const NEST_LIMIT: usize = 64;

#[derive(Clone, Copy)]
struct Conditional {
    start: usize,
    end: usize,
}

struct Loop {
    start: usize,
    end: usize,
    count: i64,
    iteration: i64,
}

#[derive(Default)]
pub(super) struct Blocks {
    conditions: Vec<Conditional>,
    loops: Vec<Loop>,
}

impl Blocks {
    pub(super) fn enter_if(&mut self, start: usize, end: usize) -> Result<(), Fault> {
        if start >= end {
            return Err(Fault::Invalid("IF target order"));
        }
        push(&mut self.conditions, Conditional { start, end })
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
        if running.count < 0 || running.iteration < running.count {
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

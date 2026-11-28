use super::calls::Parameters;
use super::value::Bytes;
use super::{Fault, Frame, Pc};

const TASK_LIMIT: usize = 256;

#[derive(Clone)]
pub(super) struct Task {
    pub(super) name: Bytes<'static>,
    pub(super) entry: Pc,
    pub(super) enabled: bool,
    pub(super) active: bool,
    pub(super) priority: i64,
}

pub(super) struct Context<'a> {
    pub(super) task: Task,
    pub(super) pc: Pc,
    pub(super) frame: Frame<'a>,
    pub(super) callers: Vec<Frame<'a>>,
    pub(super) arguments: Parameters<'a>,
    pub(super) wake: i64,
}

#[derive(Default)]
pub(super) struct Scheduler<'a> {
    contexts: Vec<Context<'a>>,
}

impl<'a> Scheduler<'a> {
    pub(super) fn start(&mut self, context: Context<'a>) -> Result<(), Fault> {
        if let Some(current) = self.get_mut(context.task.name.get()) {
            *current = context;
            return Ok(());
        }
        if self.contexts.len() == TASK_LIMIT {
            return Err(Fault::Invalid("task limit"));
        }
        self.contexts.try_reserve(1).map_err(Fault::Allocation)?;
        self.contexts.push(context);
        Ok(())
    }

    pub(super) fn get(&self, id: &[u8]) -> Option<&Context<'a>> {
        self.contexts
            .iter()
            .find(|c| c.task.name.get().eq_ignore_ascii_case(id))
    }

    pub(super) fn get_mut(&mut self, id: &[u8]) -> Option<&mut Context<'a>> {
        self.contexts
            .iter_mut()
            .find(|c| c.task.name.get().eq_ignore_ascii_case(id))
    }

    pub(super) fn remove(&mut self, id: &[u8]) {
        self.contexts
            .retain(|c| !c.task.name.get().eq_ignore_ascii_case(id));
    }

    pub(super) fn next(&mut self) -> Option<Context<'a>> {
        let (index, _) = self
            .contexts
            .iter()
            .enumerate()
            .filter(|(_, c)| c.task.enabled && c.task.active)
            .min_by_key(|(_, c)| (c.wake, c.task.priority))?;
        Some(self.contexts.remove(index))
    }
}

impl<'a> Context<'a> {
    pub(super) fn fresh(task: Task, pc: Pc, arguments: Parameters<'a>, wake: i64) -> Self {
        Self {
            task,
            pc,
            frame: Frame::default(),
            callers: Vec::new(),
            arguments,
            wake,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduler_retains_inactive_tasks_and_wakes_in_time_order() {
        let mut scheduler = Scheduler::default();
        let pc = Pc {
            script: 0,
            index: 1,
        };
        for (name, enabled, wake, priority) in [
            (b"hidden".as_slice(), false, 0, 0),
            (b"later", true, 20, 0),
            (b"second", true, 10, 1),
            (b"first", true, 10, 0),
        ] {
            scheduler
                .start(Context::fresh(
                    Task {
                        name: Bytes::Borrowed(name),
                        entry: pc,
                        enabled,
                        active: true,
                        priority,
                    },
                    pc,
                    Parameters::default(),
                    wake,
                ))
                .unwrap();
        }
        for expected in [b"first".as_slice(), b"second", b"later"] {
            assert_eq!(scheduler.next().unwrap().task.name.get(), expected);
        }
        assert!(scheduler.next().is_none());
        assert!(scheduler.get(b"HIDDEN").is_some());
    }
}

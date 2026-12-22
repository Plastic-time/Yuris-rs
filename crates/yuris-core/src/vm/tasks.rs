use super::calls::Parameters;
use super::value::Bytes;
use super::{Fault, Frame, Pc};

const TASK_LIMIT: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Wake {
    pub(super) millis: i64,
    pub(super) frame: u64,
}

#[derive(Clone)]
pub(super) struct Task {
    pub(super) name: Bytes<'static>,
    pub(super) enabled: bool,
    pub(super) active: bool,
    pub(super) priority: i64,
    pub(super) text_line: u32,
    pub(super) next_voice: u32,
    pub(super) source_line: u32,
    pub(super) position_state: [u8; 2],
    pub(super) text_wait: bool,
}

pub(super) struct Context<'a> {
    pub(super) task: Task,
    pub(super) pc: Pc,
    pub(super) frame: Frame<'a>,
    pub(super) callers: Vec<Frame<'a>>,
    pub(super) arguments: Parameters<'a>,
    pub(super) wake: Wake,
    pub(super) visited: bool,
}

#[derive(Default)]
pub(super) struct Scheduler<'a> {
    contexts: Vec<Context<'a>>,
    restart_requested: bool,
    restart_cutoff: Option<i64>,
    pass_cutoff: Option<i64>,
    /// The pass counts the list once and walks places down from the top.
    counted: bool,
    repeated: bool,
    text_capture: Option<Bytes<'static>>,
    text_held: bool,
}

impl<'a> Scheduler<'a> {
    pub(super) fn new(version: u32) -> Self {
        Self {
            counted: matches!(version, 247 | 290 | 500),
            ..Self::default()
        }
    }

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

    /// Insert a new task while the task with priority `running` executes.
    /// The list is sorted by Z and a new task goes below its equals. A task
    /// above the running one is not visited in this pass. A lower one moves
    /// the list by one place, so the pass misses the next task in line.
    pub(super) fn create(
        &mut self,
        mut context: Context<'a>,
        running: i64,
        now: Wake,
    ) -> Result<(), Fault> {
        if !self.counted {
            return self.start(context);
        }
        let priority = context.task.priority;
        let next = self
            .contexts
            .iter_mut()
            .filter(|c| !c.visited && c.task.priority <= running)
            .min_by(|a, b| b.task.priority.cmp(&a.task.priority))
            .filter(|next| next.task.priority >= priority);
        if priority > running || next.is_none() {
            context.visited = true;
        } else if let Some(next) = next {
            next.visited = true;
            if !self.repeated && next.wake.frame >= now.frame {
                next.wake.frame = next.wake.frame.saturating_add(1);
            }
        }
        self.start(context)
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

    pub(super) fn has_active(&self) -> bool {
        self.contexts
            .iter()
            .any(|c| c.task.enabled && c.task.active)
    }

    pub(super) fn has_ready_at(&self, millis: i64) -> bool {
        self.contexts.iter().any(|context| {
            context.task.enabled
                && context.task.active
                && !context.task.text_wait
                && !self.text_is_held(&context.task)
                && context.wake.millis <= millis
        })
    }

    /// Record the task that emitted the requested dialogue record.
    pub(super) fn capture_text(&mut self, task: Bytes<'static>) {
        self.text_capture.get_or_insert(task);
    }

    /// Hold the captured line's producer after it has queued its text.
    /// The task remains available to TASKINFO and task setters.
    pub(super) fn hold_text(&mut self, task: &[u8]) {
        if self
            .text_capture
            .as_ref()
            .is_some_and(|owner| owner.get().eq_ignore_ascii_case(task))
        {
            self.text_held = true;
        }
    }

    fn text_is_held(&self, task: &Task) -> bool {
        self.text_held
            && self
                .text_capture
                .as_ref()
                .is_some_and(|held| held.get().eq_ignore_ascii_case(task.name.get()))
    }

    pub(super) fn only_text_waits(&self) -> bool {
        self.contexts
            .iter()
            .all(|c| !c.task.enabled || !c.task.active || c.task.text_wait)
    }

    /// When the virtual clock next visits a task that waits for text, unless
    /// another task runs earlier. A task that is due has been visited already
    /// and is visited again in the next frame.
    pub(super) fn text_visit(&self, clock: i64, frame: i64) -> Option<i64> {
        let runnable = |waiting| {
            self.contexts
                .iter()
                .filter(move |c| {
                    c.task.enabled
                        && c.task.active
                        && c.task.text_wait == waiting
                        && !self.text_is_held(&c.task)
                })
                .map(|c| c.wake.millis)
        };
        let visit = runnable(true)
            .map(|wake| {
                if wake > clock {
                    wake
                } else {
                    clock.saturating_add(frame)
                }
            })
            .min()?;
        runnable(false).all(|wake| visit <= wake).then_some(visit)
    }

    pub(super) fn text_wait_due(&self, now: Wake) -> bool {
        let ahead = self.counted && self.repeated;
        self.contexts
            .iter()
            .any(|c| !self.text_is_held(&c.task) && c.text_wait_due(now, ahead))
    }

    /// The text is complete. Only the tasks this frame visits continue.
    pub(super) fn release_text(&mut self, now: Wake) {
        let held = if self.text_held {
            self.text_capture.as_ref()
        } else {
            None
        };
        let ahead = self.counted && self.repeated;
        for context in &mut self.contexts {
            if context.text_wait_due(now, ahead)
                && held.is_none_or(|held| !held.get().eq_ignore_ascii_case(context.task.name.get()))
            {
                context.task.text_wait = false;
            }
        }
    }

    /// Modern engines finish the current chain and pass before restarting.
    /// 555 alone supplies a Z cutoff; omission retains it and zero clears it.
    pub(super) fn request_restart(&mut self, cutoff: Option<i64>) {
        self.restart_requested = true;
        if let Some(cutoff) = cutoff {
            self.restart_cutoff = (cutoff != 0).then_some(cutoff);
        }
    }

    pub(super) fn restart_pass(&mut self) -> bool {
        if !std::mem::take(&mut self.restart_requested) {
            return false;
        }
        self.begin_pass(true);
        true
    }

    pub(super) fn input_pass(&mut self) {
        self.begin_pass(false);
    }

    fn begin_pass(&mut self, repeated: bool) {
        self.repeated = repeated;
        self.pass_cutoff = self.restart_cutoff;
        for context in &mut self.contexts {
            context.visited = false;
        }
    }

    pub(super) fn next(&mut self, round: Option<Wake>) -> Option<Context<'a>> {
        if let Some(now) = round {
            return self.next_visit(now);
        }
        let (index, _) = self
            .contexts
            .iter()
            .enumerate()
            .filter(|(_, c)| c.task.enabled && c.task.active && !c.task.text_wait)
            .filter(|(_, c)| !self.text_is_held(&c.task))
            .min_by(|(_, a), (_, b)| {
                // Fast-forward execution chooses the earliest wake time.
                a.wake
                    .millis
                    .cmp(&b.wake.millis)
                    .then_with(|| b.task.priority.cmp(&a.task.priority))
            })?;
        Some(self.contexts.remove(index))
    }

    fn next_visit(&mut self, now: Wake) -> Option<Context<'a>> {
        loop {
            let (index, _) = self
                .contexts
                .iter()
                .enumerate()
                .filter(|(_, context)| !context.visited)
                .min_by(|(_, a), (_, b)| b.task.priority.cmp(&a.task.priority))?;
            let context = &mut self.contexts[index];
            context.visited = true;
            let selected = self
                .pass_cutoff
                .is_none_or(|cutoff| context.task.priority <= cutoff);
            if selected && self.pass_cutoff.take().is_some() && !self.restart_requested {
                // The first node in range consumes the cutoff, before E/A.
                self.restart_cutoff = None;
            }
            if !selected || !context.task.enabled || !context.task.active {
                if !self.repeated && context.wake.frame >= now.frame {
                    // A skipped node retains its FRAME count this input tick.
                    context.wake.frame = context.wake.frame.saturating_add(1);
                }
                continue;
            }
            // Inspect E/A when this node is reached: an earlier task can
            // change them in the same pass. FRAME is checked before TIME.
            if self.repeated && context.wake.frame > now.frame {
                context.wake.frame -= 1;
            }
            if !context.task.text_wait
                && context.wake.frame <= now.frame
                && context.wake.millis <= now.millis
            {
                return Some(self.contexts.remove(index));
            }
        }
    }
}

impl Task {
    pub(super) fn new(name: Bytes<'static>) -> Self {
        Self {
            name,
            enabled: true,
            active: true,
            priority: 1,
            text_line: 0,
            next_voice: 0,
            source_line: 0,
            position_state: [0; 2],
            text_wait: false,
        }
    }

    /// The operators of TASK Z. Except for addition, a result below 1 is 1.
    pub(super) fn assign_priority(&mut self, assignment: u8, value: i64) {
        let old = self.priority;
        let result = match assignment {
            0 => value,
            1 => old.wrapping_add(value),
            2 => old.wrapping_sub(value).max(1),
            3 => old.wrapping_mul(value).max(1),
            4 if value != 0 => old.wrapping_div(value).max(1),
            _ => old,
        };
        self.priority = i64::from(result as i32);
    }
}

impl<'a> Context<'a> {
    /// A visit steps the text before it counts FRAME down. The pass that
    /// repeats after a RESTART is one visit `ahead` of the frame number.
    fn text_wait_due(&self, now: Wake, ahead: bool) -> bool {
        self.task.enabled
            && self.task.active
            && self.task.text_wait
            && self.wake.frame <= now.frame + u64::from(ahead && !self.visited)
            && self.wake.millis <= now.millis
    }

    pub(super) fn fresh(task: Task, pc: Pc, arguments: Parameters<'a>, wake: Wake) -> Self {
        Self {
            task,
            pc,
            frame: Frame::default(),
            callers: Vec::new(),
            arguments,
            wake,
            visited: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_pass_ends_the_text_wait_before_the_text_task_runs_again() {
        for version in [247, 290, 500] {
            let mut scheduler = Scheduler::new(version);
            let next = Wake {
                frame: 6,
                millis: 0,
            };
            for (name, priority, text_wait) in [
                (b"story".as_slice(), 500_000, true),
                (b"text", 50_000, false),
            ] {
                let mut context = text_wait_context(name, priority, text_wait);
                context.wake = next;
                context.visited = true;
                scheduler.start(context).unwrap();
            }
            let now = Wake { frame: 5, ..next };
            assert!(!scheduler.text_wait_due(now));
            scheduler.request_restart(None);
            assert!(scheduler.restart_pass());
            assert!(scheduler.text_wait_due(now), "{version}");
            scheduler.release_text(now);
            for name in [b"story".as_slice(), b"text"] {
                let context = scheduler.next(Some(now)).unwrap();
                assert_eq!(context.task.name.get(), name, "{version}");
            }
        }
    }

    #[test]
    fn disabled_tasks_preserve_their_remaining_frame_count() {
        for version in [247, 290, 481, 500, 555] {
            let mut scheduler = Scheduler::new(version);
            let mut waiter = text_wait_context(b"waiter", 10, false);
            waiter.task.enabled = false;
            waiter.wake = Wake {
                frame: 3,
                millis: 0,
            };
            scheduler.start(waiter).unwrap();
            for frame in 2..=6 {
                scheduler.input_pass();
                assert!(
                    scheduler
                        .next(Some(Wake {
                            frame,
                            millis: frame as i64 * 16
                        }))
                        .is_none()
                );
            }
            scheduler.get_mut(b"waiter").unwrap().task.enabled = true;
            scheduler.input_pass();
            assert!(
                scheduler
                    .next(Some(Wake {
                        frame: 7,
                        millis: 112
                    }))
                    .is_none(),
                "{version}"
            );
            scheduler.input_pass();
            assert_eq!(
                scheduler
                    .next(Some(Wake {
                        frame: 8,
                        millis: 128
                    }))
                    .unwrap()
                    .task
                    .name
                    .get(),
                b"waiter",
                "{version}"
            );
        }
    }

    #[test]
    fn disabled_frame_waits_do_not_depend_on_an_earlier_restart() {
        for earlier_restart in [false, true] {
            for (enabled, active) in [(false, true), (true, false)] {
                let mut scheduler = Scheduler::new(555);
                if earlier_restart {
                    scheduler.request_restart(None);
                    assert!(scheduler.restart_pass());
                }
                let mut waiter = text_wait_context(b"waiter", 10, false);
                waiter.wake = Wake {
                    frame: 3,
                    millis: 0,
                };
                waiter.task.enabled = enabled;
                waiter.task.active = active;
                scheduler.start(waiter).unwrap();
                for frame in 2..=6 {
                    let now = Wake {
                        frame,
                        millis: frame as i64 * 16,
                    };
                    scheduler.input_pass();
                    assert!(scheduler.next(Some(now)).is_none());
                }
                let waiter = scheduler.get_mut(b"waiter").unwrap();
                waiter.task.enabled = true;
                waiter.task.active = true;
                assert_eq!(waiter.wake.frame, 8, "earlier RESTART: {earlier_restart}");
                let now = Wake {
                    frame: 7,
                    millis: 112,
                };
                scheduler.input_pass();
                assert!(scheduler.next(Some(now)).is_none());
                let now = Wake {
                    frame: 8,
                    millis: 128,
                };
                scheduler.input_pass();
                assert_eq!(
                    scheduler.next(Some(now)).unwrap().task.name.get(),
                    b"waiter"
                );
            }
        }
    }

    #[test]
    fn an_earlier_node_can_enable_a_waiting_task_before_its_repeated_visit() {
        for enabled in [false, true] {
            let now = Wake {
                frame: 1,
                millis: 16,
            };
            let mut scheduler = Scheduler::new(555);
            for (name, priority, active) in [(b"high".as_slice(), 30, true), (b"low", 10, false)] {
                let mut context = text_wait_context(name, priority, false);
                context.wake = Wake { frame: 2, ..now };
                context.task.enabled = enabled || active;
                context.task.active = !enabled || active;
                scheduler.start(context).unwrap();
            }
            scheduler.request_restart(None);
            assert!(scheduler.restart_pass());
            let mut high = scheduler.next(Some(now)).unwrap();
            assert_eq!(high.task.name.get(), b"high");
            let low = &mut scheduler.get_mut(b"low").unwrap().task;
            low.enabled = true;
            low.active = true;
            high.wake.frame = 2;
            scheduler.start(high).unwrap();
            assert_eq!(
                scheduler
                    .next(Some(now))
                    .map(|c| c.task.name.get().to_vec()),
                Some(b"low".to_vec())
            );
        }
    }

    #[test]
    fn an_earlier_node_can_disable_a_task_before_its_frame_count_is_consumed() {
        for enabled in [false, true] {
            let now = Wake {
                frame: 1,
                millis: 16,
            };
            let mut scheduler = Scheduler::new(555);
            for (name, priority) in [(b"high".as_slice(), 30), (b"low", 10)] {
                let mut context = text_wait_context(name, priority, false);
                context.wake = Wake { frame: 2, ..now };
                scheduler.start(context).unwrap();
            }
            scheduler.request_restart(None);
            assert!(scheduler.restart_pass());
            let mut high = scheduler.next(Some(now)).unwrap();
            let low = &mut scheduler.get_mut(b"low").unwrap().task;
            low.enabled = enabled;
            low.active = !enabled;
            high.wake.frame = 2;
            scheduler.start(high).unwrap();
            assert!(scheduler.next(Some(now)).is_none());
            assert_eq!(scheduler.get(b"low").unwrap().wake.frame, 2);
        }
    }

    #[test]
    fn a_blocked_node_consumes_only_one_frame_count_in_a_pass() {
        let now = Wake {
            frame: 1,
            millis: 16,
        };
        let mut scheduler = Scheduler::new(555);
        let mut context = text_wait_context(b"worker", 10, false);
        context.wake = Wake { frame: 3, ..now };
        scheduler.start(context).unwrap();
        scheduler.request_restart(None);
        assert!(scheduler.restart_pass());
        for _ in 0..3 {
            assert!(scheduler.next(Some(now)).is_none());
            assert_eq!(scheduler.get(b"worker").unwrap().wake.frame, 2);
        }
    }

    #[test]
    fn an_unreached_signed_cutoff_persists_and_zero_clears_it() {
        let mut scheduler = Scheduler::new(555);
        let mut context = text_wait_context(b"worker", 30, false);
        context.wake = Wake {
            frame: 3,
            millis: 16,
        };
        scheduler.start(context).unwrap();
        let now = Wake {
            frame: 1,
            millis: 16,
        };
        scheduler.request_restart(Some(-1));
        assert!(scheduler.restart_pass());
        assert!(scheduler.next(Some(now)).is_none());
        let later = Wake {
            frame: 2,
            millis: 33,
        };
        scheduler.input_pass();
        assert!(scheduler.next(Some(later)).is_none());
        assert_eq!(scheduler.get(b"worker").unwrap().wake.frame, 4);
        scheduler.request_restart(None);
        assert!(scheduler.restart_pass());
        assert!(scheduler.next(Some(later)).is_none());
        assert_eq!(scheduler.get(b"worker").unwrap().wake.frame, 4);
        scheduler.request_restart(Some(0));
        assert!(scheduler.restart_pass());
        assert!(scheduler.next(Some(later)).is_none());
        assert_eq!(scheduler.get(b"worker").unwrap().wake.frame, 3);
        let next = Wake {
            frame: 3,
            millis: 50,
        };
        scheduler.input_pass();
        assert_eq!(
            scheduler.next(Some(next)).unwrap().task.name.get(),
            b"worker"
        );
    }

    #[test]
    fn cutoff_consumption_precedes_enable_checks_but_frame_counting_does_not() {
        for enabled in [false, true] {
            let mut scheduler = Scheduler::new(555);
            for (name, priority) in [(b"high".as_slice(), 30), (b"paused", 10)] {
                let mut context = text_wait_context(name, priority, false);
                context.wake = Wake {
                    frame: 2,
                    millis: 16,
                };
                if name == b"paused" {
                    context.task.enabled = enabled;
                    context.task.active = !enabled;
                }
                scheduler.start(context).unwrap();
            }
            let now = Wake {
                frame: 1,
                millis: 16,
            };
            scheduler.request_restart(Some(20));
            assert!(scheduler.restart_pass());
            assert_eq!(scheduler.get(b"paused").unwrap().wake.frame, 2);
            assert!(scheduler.next(Some(now)).is_none());
            let next = Wake {
                frame: 2,
                millis: 33,
            };
            scheduler.input_pass();
            assert_eq!(scheduler.next(Some(next)).unwrap().task.name.get(), b"high");
        }
    }

    #[test]
    fn a_second_restart_finishes_the_current_partial_pass_before_revisiting_higher_z() {
        let now = Wake {
            frame: 1,
            millis: 50,
        };
        let mut scheduler = Scheduler::new(555);
        for (name, priority, frame) in [
            (b"high".as_slice(), 30, 1),
            (b"middle", 20, 2),
            (b"low", 10, 2),
        ] {
            let mut context = text_wait_context(name, priority, false);
            context.wake = Wake { frame, ..now };
            scheduler.start(context).unwrap();
        }
        scheduler.request_restart(Some(20));
        assert!(scheduler.restart_pass());
        assert_eq!(
            scheduler.next(Some(now)).unwrap().task.name.get(),
            b"middle"
        );
        scheduler.request_restart(Some(0));
        assert_eq!(scheduler.next(Some(now)).unwrap().task.name.get(), b"low");
        assert!(scheduler.next(Some(now)).is_none());
        assert!(scheduler.restart_pass());
        assert_eq!(scheduler.next(Some(now)).unwrap().task.name.get(), b"high");
    }

    #[test]
    fn a_pass_visits_as_many_places_as_the_list_had_at_its_start() {
        let task = |name, priority| {
            let mut task = Task::new(Bytes::Borrowed(name));
            task.assign_priority(0, priority);
            let pc = Pc {
                script: 1,
                index: 0,
            };
            Context::fresh(task, pc, Parameters::default(), Wake::default())
        };
        // Created Z, then the tasks that still run in this pass.
        let cases: [(i64, &[&[u8]]); 4] = [
            (3000, &[b"next", b"last"]),
            (2000, &[b"next", b"last"]),
            (1500, &[b"next", b"last"]),
            (500, &[b"created", b"last"]),
        ];
        for version in [247, 290, 500] {
            for (priority, expected) in cases {
                let mut scheduler = Scheduler::new(version);
                for (name, z) in [(b"running".as_slice(), 2000), (b"next", 1000), (b"last", 1)] {
                    scheduler.start(task(name, z)).unwrap();
                }
                let now = Wake::default();
                let next = |scheduler: &mut Scheduler<'static>, now| {
                    scheduler
                        .next(Some(now))
                        .map(|context| context.task.name.get().to_vec())
                };
                scheduler.input_pass();
                assert_eq!(next(&mut scheduler, now).unwrap(), b"running");
                scheduler
                    .create(task(b"created", priority), 2000, now)
                    .unwrap();
                for expected in expected {
                    assert_eq!(next(&mut scheduler, now).unwrap(), *expected);
                }
                assert!(next(&mut scheduler, now).is_none(), "{version} {priority}");

                scheduler.input_pass();
                let skipped = if priority == 500 {
                    b"next".as_slice()
                } else {
                    b"created"
                };
                let now = Wake {
                    frame: 1,
                    millis: 16,
                };
                assert_eq!(next(&mut scheduler, now).unwrap(), skipped);
            }
        }
    }

    #[test]
    fn tasks_at_the_same_millisecond_run_high_z_first_in_both_modes() {
        for version in [247, 290, 481, 500, 555] {
            for now in [Some(Wake::default()), None] {
                let mut scheduler = Scheduler::new(version);
                for (name, priority) in [
                    (b"consumer".as_slice(), 100),
                    (b"producer", i64::from(i32::MAX)),
                ] {
                    let mut task = Task::new(Bytes::Borrowed(name));
                    task.assign_priority(0, priority);
                    scheduler
                        .start(Context::fresh(
                            task,
                            Pc {
                                script: 1,
                                index: 0,
                            },
                            Parameters::default(),
                            Wake::default(),
                        ))
                        .unwrap();
                }
                assert_eq!(scheduler.next(now).unwrap().task.name.get(), b"producer");
                assert_eq!(scheduler.next(now).unwrap().task.name.get(), b"consumer");
            }
        }
    }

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
                        enabled,
                        active: true,
                        priority,
                        text_line: 0,
                        next_voice: 0,
                        source_line: 0,
                        position_state: [0; 2],
                        text_wait: false,
                    },
                    pc,
                    Parameters::default(),
                    Wake {
                        millis: wake,
                        frame: 0,
                    },
                ))
                .unwrap();
        }
        for expected in [b"second".as_slice(), b"first", b"later"] {
            assert_eq!(scheduler.next(None).unwrap().task.name.get(), expected);
        }
        assert!(scheduler.next(None).is_none());
        assert!(scheduler.get(b"HIDDEN").is_some());
    }

    #[test]
    fn realtime_checks_both_deadlines_and_uses_priority_among_ready_tasks() {
        let mut scheduler = Scheduler::default();
        for (name, millis, frame, priority) in [
            (b"frames".as_slice(), 20, 4, 0),
            (b"millis", 51, 2, 1),
            (b"ready", 30, 3, 2),
            (b"priority", 40, 3, 0),
        ] {
            scheduler
                .start(Context::fresh(
                    Task {
                        name: Bytes::Borrowed(name),
                        enabled: true,
                        active: true,
                        priority,
                        text_line: 0,
                        next_voice: 0,
                        source_line: 0,
                        position_state: [0; 2],
                        text_wait: false,
                    },
                    Pc {
                        script: 0,
                        index: 0,
                    },
                    Parameters::default(),
                    Wake { millis, frame },
                ))
                .unwrap();
        }
        let round = Some(Wake {
            millis: 50,
            frame: 3,
        });
        for expected in [b"ready".as_slice(), b"priority"] {
            assert_eq!(scheduler.next(round).unwrap().task.name.get(), expected);
        }
        assert!(scheduler.next(round).is_none());
        let next = Some(Wake {
            millis: 67,
            frame: 4,
        });
        scheduler.input_pass();
        for expected in [b"millis".as_slice(), b"frames"] {
            assert_eq!(scheduler.next(next).unwrap().task.name.get(), expected);
        }
    }

    #[test]
    fn the_text_visit_comes_before_every_later_runnable_task() {
        let visit = |tasks: &[(bool, bool, bool, i64)], clock| {
            let mut scheduler = Scheduler::default();
            for (index, &(enabled, active, waiting, millis)) in tasks.iter().enumerate() {
                let name = [b"a".as_slice(), b"b", b"c"][index];
                let mut context = text_wait_context(name, index as i64, waiting);
                context.task.enabled = enabled;
                context.task.active = active;
                context.wake.millis = millis;
                scheduler.start(context).unwrap();
            }
            scheduler.text_visit(clock, 16)
        };
        let waits = (true, true, true, 50);
        assert_eq!(visit(&[], 0), None);
        assert_eq!(visit(&[waits], 49), Some(50));
        assert_eq!(visit(&[waits], 50), Some(66));
        assert_eq!(visit(&[waits, (true, true, true, 40)], 30), Some(40));
        for (millis, expected) in [(49, None), (50, Some(50)), (51, Some(50))] {
            assert_eq!(visit(&[waits, (true, true, false, millis)], 0), expected);
        }
        for (enabled, active) in [(false, true), (true, false)] {
            assert_eq!(visit(&[(enabled, active, true, 50)], 0), None);
            let paused = (enabled, active, false, 10);
            assert_eq!(visit(&[waits, paused], 0), Some(50));
        }
    }

    #[test]
    fn priority_operators_work_in_32_bits() {
        let mut task = Task::new(Bytes::Borrowed(b""));
        for (old, operator, value, expected) in [
            (-5, 4, 1, 1),
            (-5, 4, 0, -5),
            (7, 4, 2, 3),
            (i64::from(i32::MAX), 1, 1, i64::from(i32::MIN)),
            (0, 0, 0x1_0000_0002, 2),
        ] {
            task.priority = old;
            task.assign_priority(operator, value);
            assert_eq!(task.priority, expected, "{old} {operator} {value}");
        }
    }

    fn text_wait_context(name: &'static [u8], priority: i64, waiting: bool) -> Context<'static> {
        Context::fresh(
            Task {
                name: Bytes::Borrowed(name),
                enabled: true,
                active: true,
                priority,
                text_line: 0,
                next_voice: 0,
                source_line: 0,
                position_state: [0; 2],
                text_wait: waiting,
            },
            Pc {
                script: 1,
                index: 7,
            },
            Parameters::default(),
            Wake {
                frame: 4,
                millis: 50,
            },
        )
    }

    #[test]
    fn text_wait_due_checks_both_inclusive_deadlines_and_runnable_flags() {
        for (enabled, active, waiting) in [
            (true, true, true),
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            let mut scheduler = Scheduler::default();
            let mut context = text_wait_context(b"producer", 0, waiting);
            context.task.enabled = enabled;
            context.task.active = active;
            scheduler.start(context).unwrap();
            assert!(!scheduler.text_wait_due(Wake {
                frame: 3,
                millis: 50
            }));
            assert!(!scheduler.text_wait_due(Wake {
                frame: 4,
                millis: 49
            }));
            let expected = enabled && active && waiting;
            assert_eq!(
                scheduler.text_wait_due(Wake {
                    frame: 4,
                    millis: 50
                }),
                expected
            );
            assert_eq!(
                scheduler.text_wait_due(Wake {
                    frame: 5,
                    millis: 61
                }),
                expected
            );
        }
    }

    #[test]
    fn a_captured_text_task_stays_visible_without_driving_the_headless_clock() {
        let mut scheduler = Scheduler::default();
        scheduler
            .start(text_wait_context(b"producer", 100, true))
            .unwrap();
        scheduler.capture_text(Bytes::Borrowed(b"PRODUCER"));
        assert_eq!(scheduler.text_visit(0, 250), Some(50));
        scheduler.hold_text(b"producer");
        let due = Wake {
            frame: 4,
            millis: 50,
        };
        scheduler.release_text(due);
        let task = &scheduler.get(b"producer").unwrap().task;
        assert!(task.enabled && task.active && task.text_wait);
        assert!(!scheduler.text_wait_due(due));
        assert_eq!(scheduler.text_visit(0, 250), None);

        // A task setter can replace the saved context; capture still holds
        // this producer without hiding it from task queries.
        scheduler.get_mut(b"producer").unwrap().task.text_wait = false;
        assert!(!scheduler.has_ready_at(50));
        assert!(scheduler.next(None).is_none());
        scheduler
            .start(text_wait_context(b"consumer", 1, true))
            .unwrap();
        assert_eq!(scheduler.text_visit(0, 250), Some(50));
        assert!(scheduler.text_wait_due(due));
        scheduler.release_text(due);
        assert_eq!(scheduler.next(None).unwrap().task.name.get(), b"consumer");
        assert!(scheduler.get(b"producer").is_some());
        assert!(scheduler.next(None).is_none());
    }

    #[test]
    fn next_blocks_waiting_producers_until_release_without_changing_their_deadlines() {
        let mut scheduler = Scheduler::default();
        scheduler
            .start(text_wait_context(b"first", 0, true))
            .unwrap();
        scheduler
            .start(text_wait_context(b"second", 1, true))
            .unwrap();
        scheduler
            .start(text_wait_context(b"worker", 7, false))
            .unwrap();
        let due = Wake {
            frame: 4,
            millis: 50,
        };
        let ready = Some(due);
        assert_eq!(scheduler.next(ready).unwrap().task.name.get(), b"worker");
        assert!(scheduler.next(ready).is_none());
        assert!(scheduler.next(None).is_none());
        for early in [(3, 50), (4, 49)] {
            scheduler.release_text(Wake {
                frame: early.0,
                millis: early.1,
            });
            assert!(scheduler.get(b"first").unwrap().task.text_wait);
        }
        let mut paused = text_wait_context(b"paused", 0, true);
        paused.task.active = false;
        scheduler.start(paused).unwrap();
        scheduler.release_text(due);
        assert!(scheduler.get(b"paused").unwrap().task.text_wait);
        scheduler.remove(b"paused");
        assert!(!scheduler.get(b"first").unwrap().task.text_wait);
        assert!(!scheduler.get(b"second").unwrap().task.text_wait);
        scheduler.input_pass();
        assert!(
            scheduler
                .next(Some(Wake {
                    frame: 3,
                    millis: 50
                }))
                .is_none()
        );
        scheduler.input_pass();
        assert!(
            scheduler
                .next(Some(Wake {
                    frame: 4,
                    millis: 49
                }))
                .is_none()
        );
        scheduler.input_pass();
        for name in [b"second".as_slice(), b"first"] {
            let context = scheduler.next(ready).unwrap();
            assert_eq!(context.task.name.get(), name);
            assert!(!context.task.text_wait);
            assert_eq!(
                context.wake,
                Wake {
                    frame: 4,
                    millis: 50
                }
            );
        }
        assert!(scheduler.next(ready).is_none());
    }
}

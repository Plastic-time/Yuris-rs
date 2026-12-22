use super::calls::Parameters;
use super::value::Bytes;
use super::{Fault, Frame, Pc};

const TASK_LIMIT: usize = 256;

/// Every engine starts its list with an unnamed group at this Z and then adds
/// SYSTEM with the same Z. The group stays empty but takes a place.
const GROUP_Z: i64 = 100;
const GROUP_PLACE: (std::cmp::Reverse<i64>, i64) = (std::cmp::Reverse(GROUP_Z), 0);

/// When a waiting task goes on. A live visit counts `frames` down and then
/// compares `millis`. A replay turns frames into time on its virtual clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Wake {
    pub(super) millis: i64,
    pub(super) frames: u64,
}

#[derive(Clone)]
pub(super) struct Task {
    pub(super) name: Bytes<'static>,
    pub(super) enabled: bool,
    pub(super) active: bool,
    pub(super) priority: i64,
    /// The order among tasks with the same Z, from the top.
    pub(super) rank: i64,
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

/// What a pass finds at the next place of the list.
pub(super) enum Visit<'a> {
    Run(Box<Context<'a>>),
    /// This task waits for its text. The next visit continues with it.
    Text,
    Done,
}

#[derive(Default)]
pub(super) struct Scheduler<'a> {
    /// Sorted by Z, highest first. The running task is outside the list.
    contexts: Vec<Context<'a>>,
    rules: Rules,
    ranks: i64,
    /// Places that the current pass still has to visit, from the bottom. The
    /// group counts.
    places: usize,
    /// The visited task that waits for its text.
    text: Option<usize>,
    restart_requested: bool,
    restart_cutoff: Option<i64>,
    pass_cutoff: Option<i64>,
    text_capture: Option<Bytes<'static>>,
    text_held: bool,
}

#[derive(Clone, Copy, Default)]
struct Rules {
    /// 247 and 290 put a new task below the ones with the same Z. A setter
    /// that keeps Z leaves the task where it is.
    below_equals: bool,
    /// 555 does not remember which tasks the pass has visited.
    repeats: bool,
}

impl<'a> Scheduler<'a> {
    pub(super) fn new(version: u32) -> Self {
        Self {
            rules: Rules {
                below_equals: matches!(version, 247 | 290),
                repeats: version == 555,
            },
            ..Self::default()
        }
    }

    /// SYSTEM as it runs in the first pass, which began with two places.
    pub(super) fn system(&mut self) -> Task {
        self.places = usize::from(!self.rules.below_equals);
        Task {
            priority: GROUP_Z,
            rank: self.rank(),
            ..Task::new(Bytes::Borrowed(b"SYSTEM"))
        }
    }

    /// Put the running task back into its place.
    pub(super) fn start(&mut self, context: Context<'a>) -> Result<(), Fault> {
        self.remove(context.task.name.get());
        if self.contexts.len() == TASK_LIMIT {
            return Err(Fault::Invalid("task limit"));
        }
        self.contexts.try_reserve(1).map_err(Fault::Allocation)?;
        let place = self
            .contexts
            .partition_point(|c| c.task.place() < context.task.place());
        self.contexts.insert(place, context);
        Ok(())
    }

    /// Insert a new task while another one runs. The pass counts places from
    /// the bottom. A task that comes in below the running one moves it up,
    /// so the pass misses the task that was next.
    pub(super) fn create(&mut self, mut context: Context<'a>) -> Result<(), Fault> {
        context.task.rank = self.rank();
        self.start(context)
    }

    /// The place next to equal Z for a task whose Z has been set.
    pub(super) fn assigned_rank(&mut self, old: i64, task: &Task) -> i64 {
        if self.rules.below_equals && old == task.priority {
            task.rank
        } else {
            self.rank()
        }
    }

    fn rank(&mut self) -> i64 {
        self.ranks += 1;
        if self.rules.below_equals {
            self.ranks
        } else {
            -self.ranks
        }
    }

    /// Move a task whose Z or rank has changed.
    pub(super) fn sort(&mut self) {
        self.contexts.sort_by_key(|c| c.task.place());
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

    /// Whether a replay has reached the end of a text wait.
    pub(super) fn text_wait_due(&self, clock: i64) -> bool {
        self.contexts
            .iter()
            .any(|c| !self.text_is_held(&c.task) && c.text_wait_due(clock))
    }

    /// The text is complete. A live pass continues the task it has stopped
    /// at. A replay continues every task whose wait has ended.
    pub(super) fn release_text(&mut self, clock: i64) {
        if let Some(index) = self.text {
            self.contexts[index].task.text_wait = false;
            return;
        }
        let held = if self.text_held {
            self.text_capture.as_ref()
        } else {
            None
        };
        for context in &mut self.contexts {
            if context.text_wait_due(clock)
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
        self.input_pass();
        true
    }

    /// The pass that a replay repeats at `clock`. Every visited FRAME wait
    /// ends one frame earlier.
    pub(super) fn replay_restart(&mut self, clock: i64, frame: i64) -> bool {
        if !self.restart_requested || self.has_ready_at(clock) {
            return false;
        }
        self.restart_requested = false;
        let first = self.restart_cutoff.map_or(0, |cutoff| {
            self.contexts.partition_point(|c| c.task.priority > cutoff)
        });
        // The first node in range consumes the cutoff, before E/A.
        if first < self.contexts.len() || self.restart_cutoff.is_some_and(|z| z >= GROUP_Z) {
            self.restart_cutoff = None;
        }
        for context in &mut self.contexts[first..] {
            if context.task.enabled && context.task.active && context.wake.frames > 0 {
                context.wake.millis = (context.wake.millis - frame).max(clock);
            }
        }
        true
    }

    pub(super) fn input_pass(&mut self) {
        self.pass_cutoff = self.restart_cutoff;
        self.places = self.contexts.len() + 1;
        self.text = None;
        for context in &mut self.contexts {
            context.visited = false;
        }
    }

    /// The next task on the virtual clock of a replay.
    pub(super) fn next(&mut self) -> Option<Context<'a>> {
        let (index, _) = self
            .contexts
            .iter()
            .enumerate()
            .filter(|(_, c)| c.task.enabled && c.task.active && !c.task.text_wait)
            .filter(|(_, c)| !self.text_is_held(&c.task))
            .min_by_key(|(_, c)| c.wake.millis)?;
        Some(self.contexts.remove(index))
    }

    /// Walk on to the next task that runs in this pass, or that waits for
    /// its text. The walk counts places down from the length that the list
    /// had at the start.
    pub(super) fn visit(&mut self, millis: i64) -> Visit<'a> {
        loop {
            let index = if let Some(index) = self.text.take() {
                if self.contexts[index].task.text_wait {
                    continue;
                }
                index
            } else {
                if self.places == 0 {
                    return Visit::Done;
                }
                let place = (self.contexts.len() + 1).checked_sub(self.places);
                self.places -= 1;
                let Some(place) = place else { continue };
                let group = self
                    .contexts
                    .partition_point(|c| c.task.place() < GROUP_PLACE);
                let index = place - usize::from(place > group);
                let priority = if place == group {
                    GROUP_Z
                } else {
                    self.contexts[index].task.priority
                };
                let selected = self.pass_cutoff.is_none_or(|cutoff| priority <= cutoff);
                if selected && self.pass_cutoff.take().is_some() && !self.restart_requested {
                    // The first node in range consumes the cutoff, before E/A.
                    self.restart_cutoff = None;
                }
                // Inspect E/A when this node is reached: an earlier task can
                // change them in the same pass.
                if !selected || place == group {
                    continue;
                }
                let context = &mut self.contexts[index];
                if !context.task.enabled || !context.task.active {
                    continue;
                }
                if context.visited && !self.rules.repeats {
                    continue;
                }
                context.visited = true;
                if context.task.text_wait {
                    self.text = Some(index);
                    return Visit::Text;
                }
                index
            };
            // FRAME is counted before TIME is checked.
            let wake = &mut self.contexts[index].wake;
            wake.frames = wake.frames.saturating_sub(1);
            if wake.frames == 0 && wake.millis <= millis {
                return Visit::Run(Box::new(self.contexts.remove(index)));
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
            rank: 0,
            text_line: 0,
            next_voice: 0,
            source_line: 0,
            position_state: [0; 2],
            text_wait: false,
        }
    }

    fn place(&self) -> (std::cmp::Reverse<i64>, i64) {
        (std::cmp::Reverse(self.priority), self.rank)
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
    fn text_wait_due(&self, clock: i64) -> bool {
        self.task.enabled && self.task.active && self.task.text_wait && self.wake.millis <= clock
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

    const VERSIONS: [u32; 5] = [247, 290, 481, 500, 555];

    fn context(name: &'static [u8], priority: i64, frames: u64) -> Context<'static> {
        Context::fresh(
            Task {
                priority,
                ..Task::new(Bytes::Borrowed(name))
            },
            Pc {
                script: 1,
                index: 7,
            },
            Parameters::default(),
            Wake { frames, millis: 0 },
        )
    }

    fn scheduler(version: u32, tasks: &[(&'static [u8], i64, u64)]) -> Scheduler<'static> {
        let mut scheduler = Scheduler::new(version);
        for &(name, priority, frames) in tasks {
            scheduler.create(context(name, priority, frames)).unwrap();
        }
        scheduler
    }

    fn run(scheduler: &mut Scheduler<'static>, millis: i64) -> Option<Context<'static>> {
        match scheduler.visit(millis) {
            Visit::Run(context) => Some(*context),
            Visit::Text => panic!("the task waits for text"),
            Visit::Done => None,
        }
    }

    fn name(scheduler: &mut Scheduler<'static>) -> Option<&'static [u8]> {
        run(scheduler, 0).map(|context| match context.task.name {
            Bytes::Borrowed(name) => name,
            _ => unreachable!(),
        })
    }

    /// Run a whole pass. Every task yields for one frame.
    fn pass(scheduler: &mut Scheduler<'static>) -> Vec<Vec<u8>> {
        let mut names = Vec::new();
        while let Some(mut context) = run(scheduler, 0) {
            names.push(context.task.name.get().to_vec());
            context.wake.frames = 1;
            scheduler.start(context).unwrap();
        }
        names
    }

    #[test]
    fn a_repeated_pass_ends_the_text_wait_before_the_text_task_runs_again() {
        for version in VERSIONS {
            let mut scheduler = scheduler(version, &[(b"story", 500_000, 1), (b"text", 50_000, 0)]);
            scheduler.get_mut(b"story").unwrap().task.text_wait = true;
            scheduler.input_pass();
            assert!(matches!(scheduler.visit(0), Visit::Text));
            let mut text = run(&mut scheduler, 0).unwrap();
            text.wake.frames = 1;
            scheduler.start(text).unwrap();
            scheduler.request_restart(None);
            assert!(run(&mut scheduler, 0).is_none());
            assert!(scheduler.restart_pass());
            assert!(matches!(scheduler.visit(0), Visit::Text));
            scheduler.release_text(0);
            assert_eq!(name(&mut scheduler).unwrap(), b"story", "{version}");
            assert_eq!(name(&mut scheduler).unwrap(), b"text", "{version}");
        }
    }

    #[test]
    fn a_replay_repeats_the_pass_before_its_clock_moves() {
        for (cutoff, producer) in [(None, 100), (Some(500), 100), (Some(499), 350)] {
            let mut scheduler = scheduler(555, &[(b"story", 500, 1), (b"text", 50, 1)]);
            for id in [b"story".as_slice(), b"text"] {
                scheduler.get_mut(id).unwrap().wake.millis = 350;
            }
            scheduler.get_mut(b"story").unwrap().task.text_wait = true;
            assert!(!scheduler.replay_restart(100, 250));
            scheduler.request_restart(cutoff);
            assert!(!scheduler.replay_restart(350, 250), "a task is ready");
            assert!(scheduler.replay_restart(100, 250));
            assert_eq!(scheduler.get(b"story").unwrap().wake.millis, producer);
            assert_eq!(scheduler.get(b"text").unwrap().wake.millis, 100);
            assert_eq!(scheduler.restart_cutoff, None);
            assert!(!scheduler.replay_restart(100, 250));
        }
        // A TIME wait and a paused task keep their deadlines.
        let mut scheduler = scheduler(481, &[(b"time", 2, 0), (b"paused", 1, 2)]);
        for id in [b"time".as_slice(), b"paused"] {
            scheduler.get_mut(id).unwrap().wake.millis = 600;
        }
        scheduler.get_mut(b"paused").unwrap().task.active = false;
        scheduler.request_restart(None);
        assert!(scheduler.replay_restart(100, 250));
        for id in [b"time".as_slice(), b"paused"] {
            assert_eq!(scheduler.get(id).unwrap().wake.millis, 600);
        }
    }

    #[test]
    fn disabled_tasks_preserve_their_remaining_frame_count() {
        for version in VERSIONS {
            for earlier_restart in [false, true] {
                for (enabled, active) in [(false, true), (true, false)] {
                    let mut scheduler = scheduler(version, &[(b"waiter", 10, 2)]);
                    if earlier_restart {
                        scheduler.request_restart(None);
                    }
                    let task = &mut scheduler.get_mut(b"waiter").unwrap().task;
                    task.enabled = enabled;
                    task.active = active;
                    for _ in 0..5 {
                        scheduler.input_pass();
                        assert!(run(&mut scheduler, 0).is_none());
                    }
                    let task = &mut scheduler.get_mut(b"waiter").unwrap().task;
                    task.enabled = true;
                    task.active = true;
                    scheduler.input_pass();
                    assert!(run(&mut scheduler, 0).is_none(), "{version}");
                    scheduler.input_pass();
                    assert_eq!(name(&mut scheduler).unwrap(), b"waiter", "{version}");
                }
            }
        }
    }

    #[test]
    fn an_earlier_node_decides_whether_a_later_one_counts_in_this_pass() {
        for (before, after) in [(false, true), (true, false)] {
            let mut scheduler = scheduler(555, &[(b"high", 30, 1), (b"low", 10, 1)]);
            scheduler.get_mut(b"low").unwrap().task.enabled = before;
            scheduler.input_pass();
            let high = run(&mut scheduler, 0).unwrap();
            assert_eq!(high.task.name.get(), b"high");
            scheduler.get_mut(b"low").unwrap().task.enabled = after;
            scheduler.start(high).unwrap();
            assert_eq!(run(&mut scheduler, 0).is_some(), after);
            if !after {
                assert_eq!(scheduler.get(b"low").unwrap().wake.frames, 1);
            }
        }
    }

    #[test]
    fn a_blocked_node_consumes_only_one_frame_count_in_a_pass() {
        let mut scheduler = scheduler(555, &[(b"worker", 10, 3)]);
        scheduler.input_pass();
        for _ in 0..3 {
            assert!(run(&mut scheduler, 0).is_none());
            assert_eq!(scheduler.get(b"worker").unwrap().wake.frames, 2);
        }
    }

    #[test]
    fn an_unreached_signed_cutoff_persists_and_zero_clears_it() {
        let mut scheduler = scheduler(555, &[(b"worker", 30, 2)]);
        scheduler.request_restart(Some(-1));
        assert!(scheduler.restart_pass());
        assert!(run(&mut scheduler, 0).is_none());
        scheduler.input_pass();
        assert!(run(&mut scheduler, 0).is_none());
        scheduler.request_restart(None);
        assert!(scheduler.restart_pass());
        assert!(run(&mut scheduler, 0).is_none());
        assert_eq!(scheduler.get(b"worker").unwrap().wake.frames, 2);
        scheduler.request_restart(Some(0));
        assert!(scheduler.restart_pass());
        assert!(run(&mut scheduler, 0).is_none());
        scheduler.input_pass();
        assert_eq!(name(&mut scheduler).unwrap(), b"worker");
    }

    #[test]
    fn cutoff_consumption_precedes_enable_checks_but_frame_counting_does_not() {
        for enabled in [false, true] {
            let mut scheduler = scheduler(555, &[(b"high", 30, 1), (b"paused", 10, 2)]);
            let paused = &mut scheduler.get_mut(b"paused").unwrap().task;
            paused.enabled = enabled;
            paused.active = !enabled;
            scheduler.request_restart(Some(20));
            assert!(scheduler.restart_pass());
            assert!(run(&mut scheduler, 0).is_none());
            assert_eq!(scheduler.get(b"paused").unwrap().wake.frames, 2);
            scheduler.input_pass();
            assert_eq!(name(&mut scheduler).unwrap(), b"high");
        }
    }

    #[test]
    fn a_second_restart_finishes_the_current_partial_pass_before_revisiting_higher_z() {
        let mut scheduler = scheduler(
            555,
            &[(b"high", 30, 1), (b"middle", 20, 1), (b"low", 10, 1)],
        );
        scheduler.request_restart(Some(20));
        assert!(scheduler.restart_pass());
        let middle = run(&mut scheduler, 0).unwrap();
        assert_eq!(middle.task.name.get(), b"middle");
        scheduler.request_restart(Some(0));
        scheduler.start(middle).unwrap();
        assert_eq!(name(&mut scheduler).unwrap(), b"low");
        assert!(run(&mut scheduler, 0).is_none());
        assert!(scheduler.restart_pass());
        assert_eq!(name(&mut scheduler).unwrap(), b"high");
    }

    #[test]
    fn a_pass_visits_as_many_places_as_the_list_had_at_its_start() {
        // Created Z, then the tasks that still run in this pass.
        let cases: [(i64, &[&[u8]]); 5] = [
            (3000, &[b"next", b"last"]),
            (1500, &[b"next", b"last"]),
            (500, &[b"created", b"last"]),
            (50, &[b"created", b"last"]),
            (0, &[b"last", b"created"]),
        ];
        for version in VERSIONS {
            for (priority, expected) in cases {
                let mut scheduler = scheduler(
                    version,
                    &[(b"running", 2000, 1), (b"next", 1000, 1), (b"last", 1, 1)],
                );
                scheduler.input_pass();
                let mut running = run(&mut scheduler, 0).unwrap();
                running.wake.frames = 1;
                assert_eq!(running.task.name.get(), b"running");
                scheduler.create(context(b"created", priority, 0)).unwrap();
                scheduler.start(running).unwrap();
                assert_eq!(pass(&mut scheduler), expected, "{version} {priority}");
                scheduler.input_pass();
                assert_eq!(pass(&mut scheduler).len(), 4, "{version} {priority}");
            }
        }
    }

    #[test]
    fn the_empty_group_leaves_one_place_for_the_tasks_that_system_creates() {
        for version in VERSIONS {
            for first in [true, false] {
                let mut scheduler = Scheduler::new(version);
                let system = scheduler.system();
                let wake = Wake::default();
                let mut system = Context::fresh(
                    system,
                    Pc {
                        script: 1,
                        index: 0,
                    },
                    Parameters::default(),
                    wake,
                );
                system.visited = true;
                if !first {
                    scheduler.start(system).unwrap();
                    scheduler.input_pass();
                    system = run(&mut scheduler, 0).unwrap();
                }
                for (name, z) in [(b"above".as_slice(), 200), (b"below", 5), (b"lowest", 1)] {
                    scheduler.create(context(name, z, 0)).unwrap();
                }
                system.wake.frames = 1;
                scheduler.start(system).unwrap();
                // In the old engines the group is above SYSTEM.
                let expected: &[&[u8]] = if matches!(version, 247 | 290) {
                    &[]
                } else {
                    &[b"lowest"]
                };
                assert_eq!(pass(&mut scheduler), expected, "{version}");
                scheduler.input_pass();
                assert_eq!(
                    pass(&mut scheduler),
                    [b"above".as_slice(), b"SYSTEM", b"below", b"lowest"],
                    "{version}"
                );
            }
        }
    }

    #[test]
    fn the_group_consumes_a_cutoff_that_no_task_reaches() {
        for (z, expected) in [(100, 1), (99, 0)] {
            let mut scheduler = scheduler(555, &[(b"high", 200, 0)]);
            scheduler.request_restart(Some(z));
            assert!(scheduler.restart_pass());
            assert!(run(&mut scheduler, 0).is_none());
            scheduler.input_pass();
            assert_eq!(pass(&mut scheduler).len(), expected, "{z}");
        }
    }

    #[test]
    fn a_new_task_goes_below_its_equals_in_the_old_engines_and_above_them_later() {
        for version in VERSIONS {
            let mut scheduler = scheduler(version, &[(b"first", 10, 0), (b"second", 10, 0)]);
            scheduler.input_pass();
            let old = matches!(version, 247 | 290);
            let expected: [&[u8]; 2] = if old {
                [b"first", b"second"]
            } else {
                [b"second", b"first"]
            };
            assert_eq!(pass(&mut scheduler), expected, "{version}");
            // Only the old engines leave a task alone when Z stays the same.
            let kept: [&[u8]; 2] = [b"first", b"second"];
            let lowered: [&[u8]; 2] = if old { [b"second", b"first"] } else { kept };
            for (z, expected) in [(10, kept), (11, kept), (10, lowered)] {
                let id = b"first".as_slice();
                let entry = scheduler.get_mut(id).unwrap();
                let before = entry.task.priority;
                entry.task.priority = z;
                let task = entry.task.clone();
                let rank = scheduler.assigned_rank(before, &task);
                scheduler.get_mut(id).unwrap().task.rank = rank;
                scheduler.sort();
                scheduler.input_pass();
                assert_eq!(pass(&mut scheduler), expected, "{version} {z}");
            }
        }
    }

    #[test]
    fn a_removed_task_moves_the_running_one_onto_the_next_place() {
        // 555 alone visits it again. The others know that it has run.
        for version in VERSIONS {
            let mut scheduler = scheduler(
                version,
                &[(b"running", 30, 0), (b"ended", 20, 1), (b"last", 10, 1)],
            );
            scheduler.input_pass();
            let mut running = run(&mut scheduler, 0).unwrap();
            running.wake.frames = 1;
            scheduler.remove(b"ended");
            scheduler.start(running).unwrap();
            let again: &[&[u8]] = if version == 555 {
                &[b"running", b"last"]
            } else {
                &[b"last"]
            };
            assert_eq!(pass(&mut scheduler), again, "{version}");
        }
    }

    #[test]
    fn tasks_at_the_same_millisecond_run_high_z_first_in_both_modes() {
        for version in VERSIONS {
            for live in [true, false] {
                let mut scheduler = scheduler(
                    version,
                    &[(b"consumer", 100, 0), (b"producer", i64::from(i32::MAX), 0)],
                );
                scheduler.input_pass();
                for expected in [b"producer", b"consumer"] {
                    let next = if live {
                        run(&mut scheduler, 0)
                    } else {
                        scheduler.next()
                    };
                    assert_eq!(next.unwrap().task.name.get(), expected);
                }
            }
        }
    }

    #[test]
    fn a_replay_retains_inactive_tasks_and_wakes_in_time_order() {
        let mut scheduler = scheduler(
            481,
            &[
                (b"hidden", 0, 0),
                (b"later", 0, 0),
                (b"second", 1, 0),
                (b"first", 0, 0),
            ],
        );
        scheduler.get_mut(b"hidden").unwrap().task.enabled = false;
        for (id, millis) in [(b"later".as_slice(), 20), (b"second", 10), (b"first", 10)] {
            scheduler.get_mut(id).unwrap().wake.millis = millis;
        }
        for expected in [b"second".as_slice(), b"first", b"later"] {
            assert_eq!(scheduler.next().unwrap().task.name.get(), expected);
        }
        assert!(scheduler.next().is_none());
        assert!(scheduler.get(b"HIDDEN").is_some());
    }

    #[test]
    fn a_live_pass_checks_frames_and_time() {
        let mut scheduler = scheduler(
            481,
            &[
                (b"frames", 0, 2),
                (b"millis", 1, 0),
                (b"ready", 2, 1),
                (b"priority", 0, 1),
            ],
        );
        for (id, millis) in [
            (b"millis".as_slice(), 51),
            (b"ready", 50),
            (b"priority", 40),
        ] {
            scheduler.get_mut(id).unwrap().wake.millis = millis;
        }
        for (millis, expected) in [
            (50, [b"ready".as_slice(), b"priority"]),
            (67, [b"millis", b"frames"]),
        ] {
            scheduler.input_pass();
            for expected in expected {
                let next = run(&mut scheduler, millis).unwrap();
                assert_eq!(next.task.name.get(), expected);
            }
            assert!(run(&mut scheduler, millis).is_none());
        }
    }

    #[test]
    fn the_text_visit_comes_before_every_later_runnable_task() {
        let visit = |tasks: &[(bool, bool, bool, i64)], clock| {
            let mut scheduler = Scheduler::default();
            for (index, &(enabled, active, waiting, millis)) in tasks.iter().enumerate() {
                let name = [b"a".as_slice(), b"b", b"c"][index];
                let mut context = context(name, index as i64, 0);
                context.task.text_wait = waiting;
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

    #[test]
    fn a_text_wait_ends_at_its_deadline_for_runnable_tasks() {
        for (enabled, active, waiting) in [
            (true, true, true),
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            let mut scheduler = scheduler(481, &[(b"producer", 0, 1)]);
            let context = scheduler.get_mut(b"producer").unwrap();
            context.wake.millis = 50;
            context.task.enabled = enabled;
            context.task.active = active;
            context.task.text_wait = waiting;
            let due = enabled && active && waiting;
            assert!(!scheduler.text_wait_due(49));
            assert_eq!(scheduler.text_wait_due(50), due);
            scheduler.release_text(49);
            let wait =
                |scheduler: &Scheduler<'_>| scheduler.get(b"producer").unwrap().task.text_wait;
            assert_eq!(wait(&scheduler), waiting);
            scheduler.release_text(50);
            assert_eq!(wait(&scheduler), waiting && !due);
        }
    }

    #[test]
    fn a_captured_text_task_stays_visible_without_driving_the_headless_clock() {
        let mut scheduler = scheduler(481, &[(b"producer", 100, 1)]);
        let producer = scheduler.get_mut(b"producer").unwrap();
        producer.wake.millis = 50;
        producer.task.text_wait = true;
        scheduler.capture_text(Bytes::Borrowed(b"PRODUCER"));
        assert_eq!(scheduler.text_visit(0, 250), Some(50));
        scheduler.hold_text(b"producer");
        scheduler.release_text(50);
        let task = &scheduler.get(b"producer").unwrap().task;
        assert!(task.enabled && task.active && task.text_wait);
        assert!(!scheduler.text_wait_due(50));
        assert_eq!(scheduler.text_visit(0, 250), None);

        // A task setter can replace the saved context; capture still holds
        // this producer without hiding it from task queries.
        scheduler.get_mut(b"producer").unwrap().task.text_wait = false;
        assert!(!scheduler.has_ready_at(50));
        assert!(scheduler.next().is_none());
        let mut consumer = context(b"consumer", 1, 1);
        consumer.wake.millis = 50;
        consumer.task.text_wait = true;
        scheduler.create(consumer).unwrap();
        assert_eq!(scheduler.text_visit(0, 250), Some(50));
        assert!(scheduler.text_wait_due(50));
        scheduler.release_text(50);
        assert_eq!(scheduler.next().unwrap().task.name.get(), b"consumer");
        assert!(scheduler.get(b"producer").is_some());
        assert!(scheduler.next().is_none());
    }

    #[test]
    fn unfinished_text_blocks_only_its_own_task() {
        let mut scheduler = scheduler(
            481,
            &[(b"first", 9, 1), (b"second", 8, 1), (b"worker", 7, 1)],
        );
        for id in [b"first".as_slice(), b"second"] {
            scheduler.get_mut(id).unwrap().task.text_wait = true;
        }
        scheduler.input_pass();
        assert!(matches!(scheduler.visit(0), Visit::Text));
        assert!(matches!(scheduler.visit(0), Visit::Text));
        scheduler.release_text(0);
        assert_eq!(name(&mut scheduler).unwrap(), b"second");
        assert!(scheduler.get(b"first").unwrap().task.text_wait);
        assert_eq!(scheduler.get(b"first").unwrap().wake.frames, 1);
        assert_eq!(name(&mut scheduler).unwrap(), b"worker");
        assert!(run(&mut scheduler, 0).is_none());
        assert!(scheduler.next().is_none());
    }
}

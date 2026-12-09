//! Shared oracle inputs and append-only native observations between checkpoints.
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufRead, Read};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Tick {
    pub ms: i64,
    pub x: i64,
    pub y: i64,
    pub left: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Files {
    pub ticks: PathBuf,
    pub environment: PathBuf,
    pub window_states: Option<PathBuf>,
    pub window_activity: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Inputs {
    pub ticks: Vec<Tick>,
    pub environment: BTreeMap<usize, [i64; 8]>,
    pub window_states: BTreeMap<usize, [i64; 6]>,
    pub window_activity: BTreeMap<usize, i64>,
    pub display_size: (i64, i64),
}

pub(super) fn bounded_file(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "oracle input file exceeds its limit",
        ));
    }
    Ok(bytes)
}

pub(super) fn load(files: &Files) -> io::Result<Inputs> {
    let input = bounded_file(&files.ticks, 2 * 1024 * 1024)?;
    let mut ticks: Vec<Tick> = Vec::new();
    for line in input.as_slice().lines() {
        let values = numbers(&line?)?;
        let [frame, ms, x, y, left] = values.as_slice() else {
            return Err(invalid("expected frame, milliseconds, X, Y, left"));
        };
        if *frame != ticks.len() as i64 + 1
            || *ms < 0
            || ticks.last().is_some_and(|previous| previous.ms > *ms)
            || !matches!(left, 0 | 1)
            || ticks.len() >= 100_000
        {
            return Err(invalid("invalid or non-monotonic oracle input"));
        }
        ticks.push(Tick {
            ms: *ms,
            x: *x,
            y: *y,
            left: *left == 1,
        });
    }
    if ticks.is_empty() {
        return Err(invalid("empty oracle input"));
    }

    let input = bounded_file(&files.environment, 16 * 1024 * 1024)?;
    let mut environment = BTreeMap::new();
    for line in input.as_slice().lines() {
        let values = numbers(&line?)?;
        let [frame, rest @ ..] = values.as_slice() else {
            return Err(invalid("empty oracle environment row"));
        };
        let row: [i64; 8] = rest
            .try_into()
            .map_err(|_| invalid("oracle environment needs eight fields"))?;
        let frame = usize::try_from(*frame)
            .map_err(|_| invalid("oracle environment frame is out of range"))?;
        if frame == 0
            || frame > ticks.len()
            || row[2] <= 0
            || row[3] <= 0
            || row[6] <= 0
            || row[7] <= 0
            || !matches!(row[5], 0 | 1)
            || environment.insert(frame, row).is_some()
        {
            return Err(invalid("invalid or duplicate oracle environment row"));
        }
    }
    let display_size = environment
        .first_key_value()
        .map(|(_, row)| (row[6], row[7]))
        .ok_or_else(|| invalid("empty oracle window environment"))?;
    if environment
        .values()
        .any(|row| (row[6], row[7]) != display_size)
    {
        return Err(invalid("oracle display dimensions changed during the run"));
    }

    let mut window_states = BTreeMap::new();
    if let Some(path) = &files.window_states {
        let input = bounded_file(path, 8 * 1024 * 1024)?;
        for line in input.as_slice().lines() {
            let values = numbers(&line?)?;
            let [frame, rest @ ..] = values.as_slice() else {
                return Err(invalid("empty oracle window state row"));
            };
            let row: [i64; 6] = rest.try_into().map_err(|_| {
                invalid("oracle window states need two mode bytes and four registration slots")
            })?;
            let frame = usize::try_from(*frame)
                .map_err(|_| invalid("oracle window state frame is out of range"))?;
            if frame > ticks.len()
                || i8::try_from(row[0]).is_err()
                || i8::try_from(row[1]).is_err()
                || row[2..].iter().any(|&value| i32::try_from(value).is_err())
                || window_states.insert(frame, row).is_some()
            {
                return Err(invalid("invalid or duplicate oracle window state"));
            }
        }
    }
    let mut window_activity = BTreeMap::new();
    if let Some(path) = &files.window_activity {
        let input = bounded_file(path, 8 * 1024 * 1024)?;
        for line in input.as_slice().lines() {
            let values = numbers(&line?)?;
            let [frame, active] = values.as_slice() else {
                return Err(invalid(
                    "oracle activity rows need a frame and one signed byte",
                ));
            };
            let frame = usize::try_from(*frame)
                .map_err(|_| invalid("oracle activity frame is out of range"))?;
            if frame > ticks.len()
                || i8::try_from(*active).is_err()
                || window_activity.insert(frame, *active).is_some()
            {
                return Err(invalid("invalid or duplicate oracle window activity"));
            }
        }
    }
    Ok(Inputs {
        ticks,
        environment,
        window_states,
        window_activity,
        display_size,
    })
}

fn numbers(line: &str) -> io::Result<Vec<i64>> {
    line.split('\t')
        .map(|field| {
            field
                .parse()
                .map_err(|_| invalid("invalid oracle numeric field"))
        })
        .collect()
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

impl Inputs {
    pub(super) fn validate_refresh(
        &self,
        old_ticks: &[Tick],
        old_env: &BTreeMap<usize, [i64; 8]>,
        old_states: &BTreeMap<usize, [i64; 6]>,
        old_activity: &BTreeMap<usize, i64>,
        consumed: usize,
    ) -> io::Result<()> {
        if self.ticks.len() != old_ticks.len() || consumed > old_ticks.len() {
            return Err(invalid(
                "oracle input tick count or consumed prefix changed",
            ));
        }
        for (index, (new, old)) in self.ticks.iter().zip(old_ticks).enumerate() {
            if new.ms != old.ms || index < consumed && new != old {
                return Err(invalid(
                    "oracle input clock or consumed mouse input changed",
                ));
            }
        }
        if old_env
            .iter()
            .any(|(frame, row)| self.environment.get(frame) != Some(row))
            || old_states
                .iter()
                .any(|(frame, row)| self.window_states.get(frame) != Some(row))
            || old_activity
                .iter()
                .any(|(frame, value)| self.window_activity.get(frame) != Some(value))
        {
            return Err(invalid(
                "oracle refresh removed or changed an existing observation",
            ));
        }
        if old_env
            .values()
            .any(|row| (row[6], row[7]) != self.display_size)
        {
            return Err(invalid("oracle refresh changed the observed display size"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    const TICKS: &str = "1\t0\t-4\t5\t0\n2\t16\t6\t7\t1\n3\t16\t8\t9\t0\n";
    const ENV: &str = "1\t-30\t40\t640\t480\t-20\t0\t1920\t1080\n";
    const STATES: &str = "0\t-128\t127\t-2147483648\t2147483647\t-1\t0\n";

    struct Fixture {
        directory: PathBuf,
        files: Files,
    }

    impl Fixture {
        fn new(ticks: &str, environment: &str, states: Option<&str>) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let directory = std::env::temp_dir().join(format!(
                "yuris-oracle-inputs-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            fs::create_dir(&directory).unwrap();
            let files = Files {
                ticks: directory.join("ticks.tsv"),
                environment: directory.join("environment.tsv"),
                window_states: states.map(|_| directory.join("states.tsv")),
                window_activity: None,
            };
            fs::write(&files.ticks, ticks).unwrap();
            fs::write(&files.environment, environment).unwrap();
            if let Some(states) = states {
                fs::write(files.window_states.as_ref().unwrap(), states).unwrap();
            }
            Self { directory, files }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            for name in ["ticks.tsv", "environment.tsv", "states.tsv", "activity.tsv"] {
                let _ = fs::remove_file(self.directory.join(name));
            }
            let _ = fs::remove_dir(&self.directory);
        }
    }

    fn invalid<T: std::fmt::Debug>(result: io::Result<T>) {
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    fn row(values: &[i64]) -> String {
        let fields: Vec<_> = values.iter().map(ToString::to_string).collect();
        format!("{}\n", fields.join("\t"))
    }

    fn sample() -> Inputs {
        Inputs {
            ticks: vec![
                Tick {
                    ms: 0,
                    x: -4,
                    y: 5,
                    left: false,
                },
                Tick {
                    ms: 16,
                    x: 6,
                    y: 7,
                    left: true,
                },
                Tick {
                    ms: 16,
                    x: 8,
                    y: 9,
                    left: false,
                },
            ],
            environment: BTreeMap::from([(1, [-30, 40, 640, 480, -20, 0, 1920, 1080])]),
            window_states: BTreeMap::from([(
                0,
                [-128, 127, i64::from(i32::MIN), i64::from(i32::MAX), -1, 0],
            )]),
            window_activity: BTreeMap::new(),
            display_size: (1920, 1080),
        }
    }

    fn refresh(new: &Inputs, old: &Inputs, consumed: usize) -> io::Result<()> {
        new.validate_refresh(
            &old.ticks,
            &old.environment,
            &old.window_states,
            &old.window_activity,
            consumed,
        )
    }

    #[test]
    fn loads_ticks_and_both_observation_tables() {
        let fixture = Fixture::new(TICKS, ENV, Some(STATES));
        assert_eq!(load(&fixture.files).unwrap(), sample());
    }

    #[test]
    fn accepts_crlf_equal_timestamps_and_no_final_newline() {
        let fixture = Fixture::new(
            &TICKS.trim_end().replace('\n', "\r\n"),
            &ENV.trim_end().replace('\n', "\r\n"),
            Some(&STATES.trim_end().replace('\n', "\r\n")),
        );
        assert_eq!(load(&fixture.files).unwrap(), sample());
    }

    #[test]
    fn missing_and_explicitly_empty_window_tables_are_empty() {
        for states in [None, Some("")] {
            let fixture = Fixture::new(TICKS, ENV, states);
            assert!(load(&fixture.files).unwrap().window_states.is_empty());
        }
    }

    #[test]
    fn every_explicit_input_file_must_exist() {
        for file in 0..3 {
            let fixture = Fixture::new(TICKS, ENV, Some(STATES));
            let path = match file {
                0 => &fixture.files.ticks,
                1 => &fixture.files.environment,
                _ => fixture.files.window_states.as_ref().unwrap(),
            };
            fs::remove_file(path).unwrap();
            assert_eq!(
                load(&fixture.files).unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
        }
    }

    #[test]
    fn bounded_reads_accept_exact_limits_and_reject_extra_bytes() {
        let fixture = Fixture::new("1234", ENV, None);
        assert_eq!(bounded_file(&fixture.files.ticks, 4).unwrap(), b"1234");
        assert_eq!(
            bounded_file(&fixture.files.ticks, u64::MAX).unwrap(),
            b"1234"
        );
        invalid(bounded_file(&fixture.files.ticks, 3));
        invalid(bounded_file(&fixture.files.ticks, 0));
        fs::write(&fixture.files.ticks, "").unwrap();
        assert!(bounded_file(&fixture.files.ticks, 0).unwrap().is_empty());
    }

    #[test]
    fn file_caps_apply_to_otherwise_valid_rows() {
        for (file, limit, prefix, suffix) in [
            (0, 2 * 1024 * 1024, "1\t", "\t0\t0\t0\n"),
            (1, 16 * 1024 * 1024, "1\t", "\t0\t1\t1\t0\t0\t1\t1\n"),
            (2, 8 * 1024 * 1024, "0\t", "\t0\t0\t0\t0\t0\n"),
        ] {
            let fixture = Fixture::new("1\t0\t0\t0\t0\n", "1\t0\t0\t1\t1\t0\t0\t1\t1\n", Some(""));
            let path = match file {
                0 => &fixture.files.ticks,
                1 => &fixture.files.environment,
                _ => fixture.files.window_states.as_ref().unwrap(),
            };
            let mut text = format!(
                "{prefix}{}{suffix}",
                "0".repeat(limit - prefix.len() - suffix.len())
            );
            assert_eq!(text.len(), limit);
            fs::write(path, &text).unwrap();
            assert!(load(&fixture.files).is_ok(), "file {file}");
            text.insert(prefix.len(), '0');
            fs::write(path, &text).unwrap();
            invalid(load(&fixture.files));
        }
    }

    #[test]
    fn accepts_one_hundred_thousand_ticks_but_not_one_more() {
        let mut ticks: String = (1..=100_000)
            .map(|frame| format!("{frame}\t0\t0\t0\t0\n"))
            .collect();
        let fixture = Fixture::new(&ticks, ENV, None);
        assert_eq!(load(&fixture.files).unwrap().ticks.len(), 100_000);
        ticks.push_str("100001\t0\t0\t0\t0\n");
        fs::write(&fixture.files.ticks, ticks).unwrap();
        invalid(load(&fixture.files));
    }

    #[test]
    fn rejects_bad_tick_rows() {
        for ticks in [
            "",
            "\n",
            "0\t0\t0\t0\t0",
            "2\t0\t0\t0\t0",
            "1\t-1\t0\t0\t0",
            "1\t0\t0\t0\t2",
            "1\t0\t0\t0\t-1",
            "1\t0\t0\t0",
            "1\t0\t0\t0\t0\t0",
            "1\t0\tx\t0\t0",
            "1\t9223372036854775808\t0\t0\t0",
            "1\t0\t0\t0\t0\n3\t1\t0\t0\t0",
            "1\t0\t0\t0\t0\n1\t1\t0\t0\t0",
            "1\t1\t0\t0\t0\n2\t0\t0\t0\t0",
        ] {
            let fixture = Fixture::new(ticks, ENV, None);
            invalid(load(&fixture.files));
        }
    }

    #[test]
    fn rejects_bad_environment_rows_and_display_changes() {
        for (index, value) in [
            (0, -1),
            (0, 0),
            (0, 4),
            (3, 0),
            (4, -1),
            (6, 2),
            (7, 0),
            (8, -1),
        ] {
            let mut values = [1, -30, 40, 640, 480, -20, 0, 1920, 1080];
            values[index] = value;
            let fixture = Fixture::new(TICKS, &row(&values), None);
            invalid(load(&fixture.files));
        }
        for environment in [
            String::new(),
            "1\t0\t0\t1".to_owned(),
            "1\t0\t0\t1\t1\t0\t0\t1\t1\t0".to_owned(),
            format!("{ENV}{ENV}"),
            format!("{ENV}2\t0\t0\t1\t1\t0\t0\t1921\t1080\n"),
        ] {
            let fixture = Fixture::new(TICKS, &environment, None);
            invalid(load(&fixture.files));
        }
    }

    #[test]
    fn window_frames_include_zero_and_the_last_tick() {
        let states = format!("{STATES}3\t127\t-128\t0\t-1\t2147483647\t-2147483648\n");
        let fixture = Fixture::new(TICKS, ENV, Some(&states));
        let loaded = load(&fixture.files).unwrap();
        assert_eq!(loaded.window_states.len(), 2);
        assert!(loaded.window_states.contains_key(&3));
    }

    #[test]
    fn rejects_bad_window_state_rows() {
        for (index, value) in [
            (0, -1),
            (0, 4),
            (1, -129),
            (1, 128),
            (2, -129),
            (2, 128),
            (3, -2147483649),
            (6, 2147483648),
        ] {
            let mut values = [0, 0, 0, -1, -1, -1, -1];
            values[index] = value;
            let fixture = Fixture::new(TICKS, ENV, Some(&row(&values)));
            invalid(load(&fixture.files));
        }
        for states in [
            "0\t0\t0\t0\t0\t0".to_owned(),
            "0\t0\t0\t0\t0\t0\t0\t0".to_owned(),
            format!("{STATES}{STATES}"),
        ] {
            let fixture = Fixture::new(TICKS, ENV, Some(&states));
            invalid(load(&fixture.files));
        }
    }

    #[test]
    fn activity_rows_are_optional_bounded_and_keep_signed_native_values() {
        let mut fixture = Fixture::new(TICKS, ENV, Some(STATES));
        assert!(load(&fixture.files).unwrap().window_activity.is_empty());
        let activity = fixture.directory.join("activity.tsv");
        fixture.files.window_activity = Some(activity.clone());
        fs::write(&activity, "0\t-128\n1\t0\n3\t127\n").unwrap();
        assert_eq!(
            load(&fixture.files).unwrap().window_activity,
            BTreeMap::from([(0, -128), (1, 0), (3, 127)])
        );
        for bytes in [
            b"0\n".as_slice(),
            b"0\t0\t0\n",
            b"-1\t0\n",
            b"4\t0\n",
            b"0\t-129\n",
            b"0\t128\n",
            b"0\t1\n0\t1\n",
            b"\xff",
        ] {
            fs::write(&activity, bytes).unwrap();
            invalid(load(&fixture.files));
        }
    }

    #[test]
    fn activity_refresh_never_removes_or_replaces_observations() {
        let mut old = sample();
        old.window_activity.insert(1, 0);
        let mut changed = old.clone();
        changed.window_activity.insert(1, 1);
        invalid(refresh(&changed, &old, 1));
        changed.window_activity.clear();
        invalid(refresh(&changed, &old, 1));
        let mut appended = old.clone();
        appended.window_activity.insert(3, 1);
        refresh(&appended, &old, 1).unwrap();
    }

    #[test]
    fn rejects_invalid_utf8_in_each_table() {
        for file in 0..3 {
            let fixture = Fixture::new(TICKS, ENV, Some(STATES));
            let path = match file {
                0 => &fixture.files.ticks,
                1 => &fixture.files.environment,
                _ => fixture.files.window_states.as_ref().unwrap(),
            };
            fs::write(path, [0xff]).unwrap();
            invalid(load(&fixture.files));
        }
    }

    #[test]
    fn unchanged_refreshes_accept_any_valid_consumed_prefix() {
        let old = sample();
        for consumed in 0..=old.ticks.len() {
            refresh(&old, &old, consumed).unwrap();
        }
    }

    #[test]
    fn refresh_allows_future_mouse_changes_and_new_observations() {
        let old = sample();
        let mut new = old.clone();
        new.ticks[1].x = -900;
        new.ticks[1].y = 800;
        new.ticks[1].left = false;
        new.ticks[2].left = true;
        new.environment
            .insert(2, [0, 0, 800, 600, 0, 1, 1920, 1080]);
        new.window_states.insert(3, [0, 0, -1, -1, -1, -1]);
        refresh(&new, &old, 1).unwrap();
    }

    #[test]
    fn refresh_rejects_any_changed_consumed_mouse_field() {
        let old = sample();
        for index in 0..2 {
            for field in 0..3 {
                let mut new = old.clone();
                match field {
                    0 => new.ticks[index].x += 1,
                    1 => new.ticks[index].y += 1,
                    _ => new.ticks[index].left = !new.ticks[index].left,
                }
                invalid(refresh(&new, &old, 2));
            }
        }
    }

    #[test]
    fn refresh_keeps_every_clock_and_the_total_tick_count() {
        let old = sample();
        for index in 0..old.ticks.len() {
            let mut new = old.clone();
            new.ticks[index].ms += 1;
            invalid(refresh(&new, &old, 0));
        }
        let mut shorter = old.clone();
        shorter.ticks.pop();
        invalid(refresh(&shorter, &old, 0));
        let mut longer = old.clone();
        longer.ticks.push(old.ticks.last().unwrap().clone());
        invalid(refresh(&longer, &old, 0));
        invalid(refresh(&old, &old, old.ticks.len() + 1));
    }

    #[test]
    fn refresh_never_drops_or_replaces_existing_observations() {
        let mut old = sample();
        old.environment
            .insert(3, [0, 0, 800, 600, 0, 0, 1920, 1080]);
        old.window_states.insert(3, [0, 0, -1, -1, -1, -1]);
        for key in [1, 3] {
            let mut new = old.clone();
            new.environment.remove(&key);
            invalid(refresh(&new, &old, 1));
            for field in 0..8 {
                let mut new = old.clone();
                new.environment.get_mut(&key).unwrap()[field] += 1;
                invalid(refresh(&new, &old, 1));
            }
        }
        for key in [0, 3] {
            let mut new = old.clone();
            new.window_states.remove(&key);
            invalid(refresh(&new, &old, 1));
            for field in 0..6 {
                let mut new = old.clone();
                new.window_states.get_mut(&key).unwrap()[field] += 1;
                invalid(refresh(&new, &old, 1));
            }
        }
    }

    #[test]
    fn refresh_keeps_the_observed_display_size() {
        let old = sample();
        let mut new = old.clone();
        new.display_size.0 += 1;
        invalid(refresh(&new, &old, 1));
    }
}

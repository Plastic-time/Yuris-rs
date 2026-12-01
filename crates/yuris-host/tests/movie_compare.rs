//! Optional streaming comparison against an independently installed decoder.
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek};
use std::ops::{Deref, DerefMut};
use std::process::{Child, Command, Stdio};

use yuris_host::movie::{
    ElementaryStream, MediaTime, MovieDecoder, Mp2Audio, MpegVideo, PacketKind,
};

struct ReferenceUnit {
    time: Option<MediaTime>,
    samples: u64,
}
fn reference_command(executable: impl AsRef<std::ffi::OsStr>) -> Command {
    let command = Command::new(executable);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;
        let mut command = command;
        command.creation_flags(0x0800_0000);
        command
    };
    command
}
fn reference_times(path: &std::ffi::OsStr, stream: &str) -> VecDeque<ReferenceUnit> {
    let mut units = read_reference_times(path, stream, false);
    if stream == "v:0" && !asf(path) && units.iter().any(|unit| unit.time.is_none()) {
        let generated = read_reference_times(path, stream, true);
        assert_eq!(units.len(), generated.len());
        for (unit, generated) in units.iter_mut().zip(generated) {
            if unit.time.is_some() {
                assert_eq!(
                    unit.time, generated.time,
                    "generation changed an existing PTS"
                );
            } else {
                unit.time = generated.time;
            }
        }
    }
    units
}

fn read_reference_times(
    path: &std::ffi::OsStr,
    stream: &str,
    generate: bool,
) -> VecDeque<ReferenceUnit> {
    let executable = std::env::var_os("YURIS_MOVIE_FFPROBE").unwrap_or_else(|| "ffprobe".into());
    let mut command = reference_command(executable);
    command.args(["-v", "error", "-threads", "1"]);
    if generate {
        command.args(["-fflags", "+genpts"]);
    }
    let output = command
        .args(reference_format(path))
        .arg("-i")
        .arg(path)
        .args([
            "-select_streams",
            stream,
            "-show_frames",
            "-show_entries",
            "frame=best_effort_timestamp,nb_samples:stream=time_base",
            "-of",
            "compact",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let (num, den) = text
        .lines()
        .find_map(|line| line.strip_prefix("stream|time_base="))
        .unwrap()
        .split_once('/')
        .unwrap();
    let num: i64 = num.parse().unwrap();
    let den: u32 = den.split('|').next().unwrap().parse().unwrap();
    text.lines()
        .filter(|line| line.starts_with("frame|"))
        .map(|line| {
            let pts = line
                .split('|')
                .find_map(|field| field.strip_prefix("best_effort_timestamp="))
                .unwrap();
            let time = if pts == "N/A" {
                None
            } else {
                let pts: i64 = pts.parse().unwrap();
                Some(MediaTime::new(pts.checked_mul(num).unwrap(), u64::from(den)).unwrap())
            };
            let samples = line
                .split('|')
                .find_map(|field| field.strip_prefix("nb_samples="))
                .map_or(0, |n| n.parse().unwrap());
            ReferenceUnit { time, samples }
        })
        .collect()
}

fn compare_time(
    actual: MediaTime,
    expected: Option<MediaTime>,
    maximum: &mut f64,
    missing: &mut u64,
    enforce: bool,
) {
    let Some(expected) = expected else {
        *missing += 1;
        return;
    };
    let difference = actual.checked_sub(expected).unwrap();
    let ticks = difference.ticks() as f64 * 90000.0 / difference.rate() as f64;
    *maximum = maximum.max(ticks.abs());
    assert!(
        !enforce || ticks.abs() <= 1.000001,
        "presentation timestamp differs: {actual:?} != {expected:?}"
    );
}

struct Reference(Child);
impl Deref for Reference {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}
impl DerefMut for Reference {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}
impl Drop for Reference {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            self.0.kill().ok();
        }
        self.0.wait().ok();
    }
}

fn reference_format(path: &std::ffi::OsStr) -> Vec<&'static str> {
    let mut prefix = [0; 4];
    File::open(path).unwrap().read_exact(&mut prefix).unwrap();
    if prefix == [0, 0, 1, 0xba] {
        vec!["-f", "mpeg"]
    } else {
        Vec::new()
    }
}

fn asf(path: &std::ffi::OsStr) -> bool {
    let mut prefix = [0; 4];
    File::open(path).unwrap().read_exact(&mut prefix).unwrap();
    prefix == [0x30, 0x26, 0xb2, 0x75]
}

#[test]
fn compare_elementary_video_with_ffmpeg() {
    let measure = std::env::var_os("YURIS_MOVIE_MEASURE_ONLY").is_some();
    let Some(path) = std::env::var_os("YURIS_MOVIE_VIDEO") else {
        eprintln!("YURIS_MOVIE_VIDEO is unset; skipping video reference comparison");
        return;
    };
    let executable = std::env::var_os("YURIS_MOVIE_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    let mut times = reference_times(&path, "v:0");
    let mut reference = Reference(
        reference_command(executable)
            .args(["-nostdin", "-v", "error", "-threads", "1"])
            .args([
                "-idct",
                &std::env::var("YURIS_MOVIE_IDCT").unwrap_or_else(|_| "auto".into()),
            ])
            .args(reference_format(&path))
            .arg("-i")
            .arg(&path)
            .args([
                "-map",
                "0:v:0",
                "-an",
                "-fps_mode",
                "passthrough",
                "-pix_fmt",
                "yuv420p",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let result = (|| -> io::Result<()> {
        let mut output = reference.stdout.take().unwrap();
        let mut source = File::open(&path)?;
        let mut magic = [0; 4];
        source.read_exact(&mut magic)?;
        source.rewind()?;
        let is_program = magic == [0, 0, 1, 0xba] || magic == [0x30, 0x26, 0xb2, 0x75];
        let mut movie = if is_program {
            Some(MovieDecoder::open(File::open(&path)?, File::open(&path)?)?)
        } else {
            None
        };
        let mut decoder = MpegVideo::new(source);
        let mut frames = 0_u64;
        let mut maximum = 0_i32;
        let mut worst = (0, 0, 0, 0, 0, 0, 0);
        let mut squared = 0_u64;
        let mut samples = 0_u64;
        let mut damaged = 0;
        let mut max_pts_ticks = 0.0;
        let mut missing_ref_pts = 0;
        let start = std::time::Instant::now();
        while let Some(frame) = if let Some(movie) = &mut movie {
            movie.next_video()
        } else {
            decoder.next_frame()
        }
        .map_err(|e| io::Error::new(e.kind(), format!("after {frames} frames: {e}")))?
        {
            compare_time(
                frame.timing.pts,
                times
                    .pop_front()
                    .expect("more video frames than reference times")
                    .time,
                &mut max_pts_ticks,
                &mut missing_ref_pts,
                !measure,
            );
            damaged += u64::from(frame.damaged);
            for (plane_number, (plane, stride, width, height)) in [
                (
                    &frame.y,
                    frame.stride,
                    frame.width as usize,
                    frame.height as usize,
                ),
                (
                    &frame.cb,
                    frame.chroma_stride,
                    (frame.width as usize).div_ceil(2),
                    (frame.height as usize).div_ceil(2),
                ),
                (
                    &frame.cr,
                    frame.chroma_stride,
                    (frame.width as usize).div_ceil(2),
                    (frame.height as usize).div_ceil(2),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let mut row = vec![0; width];
                for y in 0..height {
                    output.read_exact(&mut row)?;
                    for (x, (&actual, &expected)) in
                        plane[y * stride..][..width].iter().zip(&row).enumerate()
                    {
                        let difference = i32::from(actual) - i32::from(expected);
                        if difference.abs() > maximum {
                            worst = (
                                frames,
                                plane_number,
                                x,
                                y,
                                actual,
                                expected,
                                frame.picture_type,
                            );
                        }
                        maximum = maximum.max(difference.abs());
                        squared += (difference * difference) as u64;
                        samples += 1;
                    }
                }
            }
            frames += 1;
        }
        let mut extra = [0];
        assert_eq!(output.read(&mut extra)?, 0, "reference has extra frames");
        assert!(
            times.is_empty(),
            "reference has extra presentation timestamps"
        );
        let psnr = 10.0 * ((255.0 * 255.0 * samples as f64) / squared as f64).log10();
        eprintln!(
            "frames={frames} damaged={damaged} max={maximum} PSNR={psnr:.6} max_pts_ticks={max_pts_ticks:.9} missing_ref_pts={missing_ref_pts} elapsed={:?} worst={worst:?}",
            start.elapsed()
        );
        assert!(frames > 0);
        assert_eq!(damaged, 0);
        assert!(
            measure || maximum <= 4,
            "pixel difference exceeds the IDCT tolerance"
        );
        assert!(measure || psnr >= 48.0);
        if asf(&path) {
            assert!(
                psnr >= 50.0,
                "system video quality fell below the ASF check"
            );
        }
        eprintln!("measurement_only={measure}");
        Ok(())
    })();
    let status = if result.is_err() {
        reference.kill().ok();
        reference.wait()
    } else {
        reference.wait()
    };
    result.unwrap();
    assert!(status.unwrap().success());
}

#[test]
fn compare_elementary_audio_with_ffmpeg() {
    let measure = std::env::var_os("YURIS_MOVIE_MEASURE_ONLY").is_some();
    let Some(path) = std::env::var_os("YURIS_MOVIE_AUDIO") else {
        eprintln!("YURIS_MOVIE_AUDIO is unset; skipping audio reference comparison");
        return;
    };
    let executable = std::env::var_os("YURIS_MOVIE_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    let mut times = reference_times(&path, "a:0");
    let mut reference = Reference(
        reference_command(executable)
            .args(["-nostdin", "-v", "error", "-threads", "1"])
            .args(if asf(&path) {
                Vec::new()
            } else {
                vec!["-c:a", "mp2float"]
            })
            .args(reference_format(&path))
            .arg("-i")
            .arg(&path)
            .args([
                "-map",
                "0:a:0",
                "-vn",
                "-acodec",
                "pcm_f32le",
                "-f",
                "f32le",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let result = (|| -> io::Result<()> {
        let mut output = reference.stdout.take().unwrap();
        let mut file = File::open(&path)?;
        let mut magic = [0; 4];
        file.read_exact(&mut magic)?;
        file.rewind()?;
        let mut movie = if magic == [0, 0, 1, 0xba] || magic == [0x30, 0x26, 0xb2, 0x75] {
            Some(MovieDecoder::open(File::open(&path)?, File::open(&path)?)?)
        } else {
            None
        };
        let mut decoder = Mp2Audio::new(file);
        let mut samples = 0_u64;
        let mut maximum = 0.0_f64;
        let mut max_pcm = 0_i64;
        let mut squared = 0.0_f64;
        let mut worst = (0, 0.0, 0.0);
        let mut max_pts_ticks = 0.0;
        let mut missing_ref_pts = 0;
        let mut damaged_blocks = 0;
        let mut reference_start = 0;
        let mut audio_frames = 0_u64;
        let mut compared = 0_u64;
        while let Some(block) = if let Some(movie) = &mut movie {
            movie.next_audio()
        } else {
            decoder.next_block()
        }? {
            while times
                .front()
                .is_some_and(|unit| reference_start + unit.samples <= audio_frames)
            {
                reference_start += times.pop_front().unwrap().samples;
            }
            if let Some(unit) = times.front() {
                let expected = unit.time.map(|time| {
                    time.add_units(
                        (audio_frames - reference_start) as i64,
                        u64::from(block.sample_rate),
                    )
                    .unwrap()
                });
                compare_time(
                    block.timing.pts,
                    expected,
                    &mut max_pts_ticks,
                    &mut missing_ref_pts,
                    !measure,
                );
            } else {
                assert!(measure, "more audio samples than reference times");
            }
            damaged_blocks += u64::from(block.damaged);
            let mut bytes = vec![0; block.samples.len() * 4];
            let mut filled = 0;
            while filled < bytes.len() {
                match output.read(&mut bytes[filled..])? {
                    0 => break,
                    n => filled += n,
                }
            }
            assert!(
                measure || filled == bytes.len(),
                "reference audio ended early"
            );
            for (index, (&actual, raw)) in block
                .samples
                .iter()
                .zip(bytes[..filled].as_chunks::<4>().0)
                .enumerate()
            {
                let expected = f32::from_le_bytes(*raw);
                let difference = f64::from(actual) - f64::from(expected);
                if difference.abs() > maximum {
                    worst = (samples + index as u64, actual, expected);
                    maximum = difference.abs();
                }
                squared += difference * difference;
                max_pcm = max_pcm.max(
                    ((f64::from(actual) * 32768.0).round() as i64
                        - (f64::from(expected) * 32768.0).round() as i64)
                        .abs(),
                );
            }
            samples += block.samples.len() as u64;
            compared += (filled / 4) as u64;
            audio_frames += (block.samples.len() / usize::from(block.channels)) as u64;
        }
        let extra = io::copy(&mut output, &mut io::sink())?;
        assert!(measure || extra == 0, "reference has extra audio");
        while times
            .front()
            .is_some_and(|unit| reference_start + unit.samples <= audio_frames)
        {
            reference_start += times.pop_front().unwrap().samples;
        }
        assert!(
            measure || times.is_empty(),
            "reference has extra audio timestamps"
        );
        eprintln!(
            "samples={samples} max={maximum:.9} max_pcm={max_pcm} max_pts_ticks={max_pts_ticks:.9} missing_ref_pts={missing_ref_pts} damaged_blocks={damaged_blocks} rms={:.9} worst={worst:?}",
            (squared / compared.max(1) as f64).sqrt()
        );
        eprintln!(
            "measurement_only={measure} compared_samples={compared} reference_samples={}",
            compared + extra / 4
        );
        assert!(samples > 0);
        assert!(measure || maximum <= 1.0 / 32768.0);
        assert!(measure || max_pcm <= 1);
        Ok(())
    })();
    if result.is_err() {
        reference.kill().ok();
    }
    let status = reference.wait();
    result.unwrap();
    assert!(status.unwrap().success());
}

#[test]
fn measure_elementary_video_throughput() {
    let Some(path) = std::env::var_os("YURIS_MOVIE_BENCH") else {
        return;
    };
    let limit = std::env::var("YURIS_MOVIE_BENCH_FRAMES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(600);
    let source = ElementaryStream::new(File::open(path).unwrap(), PacketKind::Video(0));
    let mut decoder = MpegVideo::new(source);
    let mut times = Vec::new();
    let mut picture_times = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    let mut geometry = (0, 0);
    for i in 0..limit + 30 {
        let start = std::time::Instant::now();
        let Some(frame) = decoder.next_frame().unwrap() else {
            break;
        };
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        geometry = (frame.width, frame.height);
        assert!(!frame.damaged);
        if i >= 30 {
            times.push(elapsed);
            picture_times[frame.picture_type as usize - 1].push(elapsed);
        }
    }
    assert!(!times.is_empty());
    times.sort_by(f64::total_cmp);
    eprintln!(
        "size={geometry:?} frames={} median_ms={:.6} p95_ms={:.6} max_ms={:.6} total_ms={:.3}",
        times.len(),
        times[times.len() / 2],
        times[times.len() * 95 / 100],
        times[times.len() - 1],
        times.iter().sum::<f64>()
    );
    for (kind, mut values) in picture_times.into_iter().enumerate() {
        if values.is_empty() {
            continue;
        }
        values.sort_by(f64::total_cmp);
        eprintln!(
            "type={} count={} median_ms={:.6} max_ms={:.6}",
            kind + 1,
            values.len(),
            values[values.len() / 2],
            values[values.len() - 1]
        );
    }
}

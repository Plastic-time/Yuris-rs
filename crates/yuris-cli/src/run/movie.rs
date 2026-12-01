//! Duration emulation for headless modes and a disabled live audio device.
//! Desktop playback uses the separate worker and device-paced live boundary.
use super::Assets;
use std::fs::File;
use std::io::{self, Read};
use yuris_core::vm::{MovieBackend, MovieEvent, MovieFailure, MovieFile, MovieReply};
use yuris_host::movie::{FailureClass, MediaTime, MovieDecoder, MovieMetadata};

#[cfg(any(windows, test))]
pub(super) mod layout;
#[cfg(any(windows, test))]
pub(super) mod live;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct MovieHost {
    pub(super) settings: Option<Vec<u8>>,
    prepared: [Option<(MovieFile, MovieMetadata)>; 2],
    #[cfg(any(windows, test))]
    pub(super) live: Option<live::LiveMovies>,
    #[cfg(any(windows, test))]
    pub(super) opening: std::sync::atomic::AtomicBool,
}

impl MovieHost {
    #[cfg(any(windows, test))]
    pub(super) fn event_pumped(
        &mut self,
        event: MovieEvent<'_>,
        present: impl FnMut() -> io::Result<bool>,
    ) -> io::Result<MovieReply> {
        let (backend, file) = match event {
            MovieEvent::Prepare { backend, file, .. } => (backend, file),
            MovieEvent::Play {
                backend,
                file: Some(file),
                reuse: false,
                ..
            } => (backend, file),
            _ => return self.event(event),
        };
        let slot = usize::from(backend == MovieBackend::Mci);
        self.prepared[slot] = None;
        let file = file.clone();
        let path = file.path.clone();
        match live::background(
            &self.opening,
            move |cancel| live::duration(path, cancel),
            present,
        ) {
            Ok(Some(metadata)) => {
                let reply = reply(&metadata)?;
                self.prepared[slot] = Some((file, metadata));
                Ok(reply)
            }
            Ok(None) => Ok(MovieReply::Failed(MovieFailure::Invalid)),
            Err(error) => Ok(MovieReply::Failed(match error.kind() {
                io::ErrorKind::NotFound => MovieFailure::Missing,
                io::ErrorKind::Unsupported => MovieFailure::Unsupported,
                _ => MovieFailure::Invalid,
            })),
        }
    }
    pub(super) fn new(assets: &Assets) -> io::Result<Self> {
        let settings = if let Some(file) = assets.loose_native_file(b"yscfg.dat")? {
            let mut bytes = Vec::new();
            File::open(file.path)?.take(128).read_to_end(&mut bytes)?;
            Some(bytes)
        } else {
            None
        };
        Ok(Self {
            settings,
            ..Self::default()
        })
    }
    pub(super) fn event(&mut self, event: MovieEvent<'_>) -> io::Result<MovieReply> {
        let index = |backend| usize::from(backend == MovieBackend::Mci);
        match event {
            MovieEvent::Prepare { backend, file, .. } => self.open(index(backend), file),
            MovieEvent::Play {
                backend,
                file,
                reuse,
                ..
            } => {
                let Some(file) = file else {
                    return Ok(MovieReply::Failed(MovieFailure::Missing));
                };
                let slot = index(backend);
                if reuse {
                    return Ok(match &self.prepared[slot] {
                        Some((previous, metadata)) if previous == file => reply(metadata)?,
                        _ => MovieReply::Failed(MovieFailure::Invalid),
                    });
                }
                self.open(slot, file)
            }
            MovieEvent::Release { backend, .. } => {
                self.prepared[index(backend)] = None;
                Ok(MovieReply::Done)
            }
            MovieEvent::Stop { .. } | MovieEvent::Volume { .. } | MovieEvent::Diagnostic { .. } => {
                Ok(MovieReply::Done)
            }
        }
    }
    fn open(&mut self, slot: usize, file: &MovieFile) -> io::Result<MovieReply> {
        self.prepared[slot] = None;
        // Construct and drop COM objects on one worker. Only owned metadata
        // crosses the join, including when a GUI host already uses an STA.
        let path = file.path.clone();
        let result = std::thread::spawn(move || -> io::Result<MovieMetadata> {
            let mut movie =
                MovieDecoder::open_with_duration(File::open(&path)?, File::open(&path)?)?;
            let mut metadata = movie.metadata().clone();
            if metadata.duration.is_none() {
                metadata.duration = measure(&mut movie)?;
            }
            Ok(metadata)
        })
        .join()
        .map_err(|_| io::Error::other("movie metadata worker panicked"))?;
        match result {
            Ok(metadata) => {
                let result = reply(&metadata)?;
                self.prepared[slot] = Some((file.clone(), metadata));
                Ok(result)
            }
            Err(error) => Ok(MovieReply::Failed(match error.kind() {
                io::ErrorKind::NotFound => MovieFailure::Missing,
                io::ErrorKind::Unsupported => MovieFailure::Unsupported,
                _ => MovieFailure::Invalid,
            })),
        }
    }
}

fn reply(metadata: &MovieMetadata) -> io::Result<MovieReply> {
    let Some(duration) = metadata.duration else {
        return Ok(MovieReply::Failed(MovieFailure::Invalid));
    };
    if duration.ticks() < 0 {
        return Ok(MovieReply::Failed(MovieFailure::Invalid));
    }
    let rate = i128::from(duration.rate());
    let milliseconds = (i128::from(duration.ticks()) * 1000 + rate - 1) / rate;
    Ok(MovieReply::Opened {
        duration_ms: i64::try_from(milliseconds)
            .map_err(|_| io::Error::other("movie duration overflow"))?,
    })
}

fn measure(movie: &mut MovieDecoder) -> io::Result<Option<MediaTime>> {
    // A terminal error ends the measurement: what decoded so far is the movie.
    let mut end: Option<MediaTime> = None;
    let mut previous: Option<MediaTime> = None;
    loop {
        match movie.next_video() {
            Ok(Some(frame)) => {
                let pts = frame.timing.pts;
                let next = match (frame.format.frame_rate, previous) {
                    (Some(rate), _) => {
                        pts.add_units(i64::from(rate.denominator()), u64::from(rate.numerator()))?
                    }
                    (None, Some(previous)) => {
                        let period = pts.checked_sub(previous)?;
                        pts.add_units(period.ticks(), period.rate())?
                    }
                    (None, None) => pts,
                };
                previous = Some(pts);
                end = Some(end.map_or(next, |old| old.max(next)));
            }
            Err(error) if error.class == FailureClass::Recoverable => {}
            Ok(None) | Err(_) => break,
        }
    }
    loop {
        match movie.next_audio() {
            Ok(Some(block)) => {
                let next = block.timing.pts.add_units(
                    (block.samples.len() / usize::from(block.channels)) as i64,
                    u64::from(block.sample_rate),
                )?;
                end = Some(end.map_or(next, |old| old.max(next)));
            }
            Err(error) if error.class == FailureClass::Recoverable => {}
            Ok(None) | Err(_) => break,
        }
    }
    end.map(|end| end.checked_sub(movie.metadata().start))
        .transpose()
}

pub(super) fn codec(assets: &Assets, name: &[u8]) -> io::Result<u8> {
    let file = match assets.loose_native_file(name) {
        Ok(Some(file)) => file,
        Ok(None) | Err(_) => return Ok(0),
    };
    let Ok(mut file) = File::open(file.path) else {
        return Ok(0);
    };
    let mut prefix = [0; 5];
    let mut count = 0;
    while count < prefix.len() {
        match file.read(&mut prefix[count..]) {
            Ok(0) => break,
            Ok(n) => count += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Ok(0),
        }
    }
    Ok(if prefix[..4] == [0, 0, 1, 0xba] {
        if prefix[4] & 0xf0 == 0x20 {
            1
        } else if prefix[4] & 0xc0 == 0x40 {
            2
        } else {
            255
        }
    } else {
        255
    })
}

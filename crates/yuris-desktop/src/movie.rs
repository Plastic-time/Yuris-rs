use std::sync::Arc;
use yuris_host::movie::{MoviePlayback, MovieSurface};

pub(crate) type MovieRect = (i32, i32, i32, i32);
type Layout = Box<dyn Fn((i32, i32), bool) -> MovieRect>;

pub(crate) fn restore_client(
    locked: Option<(i32, i32)>,
    requested: (i32, i32),
    minimized: bool,
) -> Option<(i32, i32)> {
    locked.filter(|&size| !minimized && requested != size)
}

/// State shared by regular presentation and message-only native modal loops.
/// A tick only takes already converted pictures; it never advances a clock.
#[derive(Default)]
pub(crate) struct MovieFrame {
    playback: Option<MoviePlayback>,
    layout: Option<Layout>,
    pub surface: Option<Arc<MovieSurface>>,
}
pub(crate) struct MovieUpdate {
    pub rect: MovieRect,
    pub visible: bool,
    pub repaint: bool,
}
impl MovieFrame {
    pub fn configure(&mut self, playback: MoviePlayback, layout: Layout) {
        if self.playback.as_ref().is_some_and(MoviePlayback::retired) {
            self.surface = None;
        }
        self.playback = Some(playback);
        self.layout = Some(layout);
    }
    pub fn update(&mut self, client: (i32, i32), fit: bool) -> MovieUpdate {
        let mut result = MovieUpdate {
            rect: (0, 0, 0, 0),
            visible: false,
            repaint: false,
        };
        let Some(playback) = self.playback.as_ref().filter(|p| !p.retired()) else {
            return result;
        };
        result.rect = self.layout.as_ref().unwrap()(client, fit);
        let (_, _, width, height) = result.rect;
        playback.resize((width.max(1) as u32, height.max(1) as u32));
        if let Some(frame) = playback.take_video() {
            self.surface = Some(frame.surface);
            result.repaint = true;
        }
        result.visible = self.surface.is_some() && width > 0 && height > 0;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yuris_host::movie::{MediaTime, PresentedMovie};

    #[test]
    fn a_locked_movie_client_restores_resize_but_does_not_undo_minimize() {
        assert_eq!(
            restore_client(Some((800, 600)), (1000, 750), false),
            Some((800, 600))
        );
        assert_eq!(restore_client(Some((800, 600)), (800, 600), false), None);
        assert_eq!(restore_client(Some((800, 600)), (0, 0), true), None);
        assert_eq!(restore_client(None, (1000, 750), false), None);
    }

    #[test]
    fn message_only_ticks_keep_the_last_picture_until_release_without_advancing_time() {
        let p = MoviePlayback::new(MediaTime::default(), false, 7, 1.0);
        let surface = Arc::new(MovieSurface {
            size: (2, 2),
            bgra: vec![17; 16],
        });
        let mut view = MovieFrame::default();
        view.configure(p.clone(), Box::new(|_, _| (10, 20, 2, 2)));
        view.update((800, 600), false);
        p.queue_video(PresentedMovie {
            pts_ns: 0,
            end_ns: 40_000_000,
            surface: surface.clone(),
        });
        p.play(7);
        let shown = view.update((800, 600), false);
        assert_eq!(shown.rect, (10, 20, 2, 2));
        assert!(shown.visible && shown.repaint);
        assert!(Arc::ptr_eq(view.surface.as_ref().unwrap(), &surface));
        assert_eq!(p.position_ns(), 0);
        // Focus and minimize are not inputs to the movie clock or lifecycle.
        assert!(view.update((0, 0), false).visible);
        p.stop();
        let stopped = view.update((800, 600), false);
        assert!(stopped.visible && !stopped.repaint);
        assert!(Arc::ptr_eq(view.surface.as_ref().unwrap(), &surface));
        p.retire();
        assert!(!view.update((800, 600), false).visible);
        let next = MoviePlayback::new(MediaTime::default(), false, 8, 1.0);
        view.configure(next, Box::new(|_, _| (0, 0, 2, 2)));
        assert!(!view.update((800, 600), false).visible);
        assert!(view.surface.is_none());
    }

    #[test]
    fn modal_resize_clears_old_queued_pictures_before_the_new_target() {
        let p = MoviePlayback::new(MediaTime::default(), false, 1, 1.0);
        let mut view = MovieFrame::default();
        view.configure(p.clone(), Box::new(|size, _| (0, 0, size.0, size.1)));
        view.update((2, 2), false);
        p.queue_video(PresentedMovie {
            pts_ns: 0,
            end_ns: 40_000_000,
            surface: Arc::new(MovieSurface {
                size: (2, 2),
                bgra: vec![0; 16],
            }),
        });
        assert!(!view.update((4, 3), false).repaint);
        assert_eq!(p.queue_levels(), (0, 0));
        assert_eq!(p.target_size(), (4, 3));
    }
}

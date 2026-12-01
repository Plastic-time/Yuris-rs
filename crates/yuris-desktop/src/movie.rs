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
    /// None leaves the window where it is.
    pub placement: Option<(MovieRect, bool)>,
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
            placement: Some(((0, 0, 0, 0), false)),
            repaint: false,
        };
        let Some(playback) = self.playback.as_ref().filter(|p| !p.retired()) else {
            return result;
        };
        // A minimized window has no client size, and its movie plays on.
        result.placement = None;
        let rect =
            (client.0 > 0 && client.1 > 0).then(|| self.layout.as_ref().unwrap()(client, fit));
        let shown = rect.filter(|rect| rect.2 > 0 && rect.3 > 0);
        if let Some((_, _, width, height)) = shown {
            playback.resize((width as u32, height as u32));
        }
        if let Some(frame) = playback.take_video() {
            self.surface = Some(frame.surface);
            result.repaint = true;
        }
        result.placement = rect.map(|rect| (rect, shown.is_some() && self.surface.is_some()));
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
        assert_eq!(shown.placement, Some(((10, 20, 2, 2), true)));
        assert!(shown.repaint);
        assert!(Arc::ptr_eq(view.surface.as_ref().unwrap(), &surface));
        assert_eq!(p.position_ns(), 0);
        // Focus and minimize are not inputs to the movie clock or lifecycle.
        assert_eq!(view.update((0, 0), false).placement, None);
        p.stop();
        let stopped = view.update((800, 600), false);
        assert_eq!(stopped.placement, shown.placement);
        assert!(!stopped.repaint);
        assert!(Arc::ptr_eq(view.surface.as_ref().unwrap(), &surface));
        p.retire();
        assert_eq!(hidden(&mut view), Some(false));
        let next = MoviePlayback::new(MediaTime::default(), false, 8, 1.0);
        view.configure(next, Box::new(|_, _| (0, 0, 2, 2)));
        assert_eq!(hidden(&mut view), Some(false));
        assert!(view.surface.is_none());
    }

    fn hidden(view: &mut MovieFrame) -> Option<bool> {
        view.update((800, 600), false).placement.map(|p| p.1)
    }

    fn picture(pts_ns: i64, size: (u32, u32)) -> PresentedMovie {
        PresentedMovie {
            pts_ns,
            end_ns: pts_ns + 40_000_000,
            surface: Arc::new(MovieSurface {
                size,
                bgra: vec![0; 4 * (size.0 * size.1) as usize],
            }),
        }
    }

    #[test]
    fn a_resized_movie_keeps_its_pictures_until_they_are_made_again() {
        let p = MoviePlayback::new(MediaTime::default(), false, 1, 1.0);
        let mut view = MovieFrame::default();
        view.configure(p.clone(), Box::new(|size, _| (0, 0, size.0, size.1)));
        view.update((2, 2), false);
        p.play(1);
        p.queue_video(picture(0, (2, 2)));
        p.queue_video(picture(40_000_000, (2, 2)));
        assert!(view.update((4, 3), false).repaint);
        assert_eq!(p.target_size(), (4, 3));
        assert_eq!(p.queue_levels().0, 1);
        // The queued picture first, then the one in the window.
        assert_eq!(p.stale(), Some(40_000_000));
        p.refresh(40_000_000, picture(0, (4, 3)).surface);
        assert_eq!(p.stale(), Some(0));
        p.refresh(0, picture(0, (4, 3)).surface);
        assert_eq!(p.stale(), None);
        assert!(view.update((4, 3), false).repaint);
        assert_eq!(view.surface.as_ref().unwrap().size, (4, 3));
        assert!(!view.update((4, 3), false).repaint);
        assert_eq!(p.queue_levels().0, 1);
    }

    #[test]
    fn a_minimized_or_empty_movie_keeps_its_size_and_its_picture() {
        let p = MoviePlayback::new(MediaTime::default(), false, 1, 1.0);
        let mut view = MovieFrame::default();
        view.configure(p.clone(), Box::new(|size, _| (0, 0, size.0, size.1 - 1)));
        view.update((4, 4), false);
        p.play(1);
        p.queue_video(picture(0, (4, 3)));
        assert_eq!(view.update((0, 0), false).placement, None);
        assert_eq!(view.surface.as_ref().unwrap().size, (4, 3));
        assert_eq!((p.target_size(), p.stale()), ((4, 3), None));
        let empty = view.update((4, 1), false);
        assert_eq!(empty.placement, Some(((0, 0, 4, 0), false)));
        assert_eq!((p.target_size(), p.stale()), ((4, 3), None));
    }
}

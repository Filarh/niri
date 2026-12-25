//! Rate limiting of things that don't need to follow the full frame rate of the display.

use std::cell::Cell;
use std::time::{Duration, Instant};

use crate::utils::get_monotonic_time;

thread_local! {
    /// When something that skipped work needs a frame to catch up, if anything does.
    static NEXT_FRAME: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Asks for a frame at `deadline`, even if nothing else changes by then.
pub fn request_frame(deadline: Instant) {
    let deadline = NEXT_FRAME
        .get()
        .map_or(deadline, |current| current.min(deadline));
    NEXT_FRAME.set(Some(deadline));
}

/// Returns and clears the earliest requested frame time.
pub fn take_requested_frame() -> Option<Instant> {
    NEXT_FRAME.take()
}

/// Shortest time between two steps; leaves some room for frames not being evenly spaced.
pub fn interval(max_fps: u8) -> Duration {
    match max_fps {
        0 => Duration::ZERO,
        fps => Duration::from_secs(1).mul_f64(0.9) / u32::from(fps),
    }
}

/// Steps at most `max_fps` times per second; 0 is without a limit.
///
/// Steps are timed by when their frame gets presented, and so are the frames that this asks for:
/// one that is only as long after the last frame was drawn can turn out to be too early, and is
/// then drawn for nothing.
#[derive(Debug, Default)]
pub struct Pace {
    last: Option<Duration>,
}

impl Pace {
    /// Takes a step and returns the time since the last one, or returns `None` and asks for a frame
    /// later if it's too early.
    pub fn step(&mut self, now: Duration, max_fps: u8) -> Option<Duration> {
        let since = self
            .last
            .map_or(Duration::MAX, |last| now.saturating_sub(last));
        if since < interval(max_fps) {
            self.request_next(max_fps);
            return None;
        }
        self.last = Some(now);
        Some(since)
    }

    /// Asks for a frame in time for the next step.
    pub fn request_next(&self, max_fps: u8) {
        let next = self.last.unwrap_or_default() + interval(max_fps);
        request_frame(Instant::now() + next.saturating_sub(get_monotonic_time()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_spaced() {
        let ms = Duration::from_millis;
        let mut pace = Pace::default();
        assert_eq!(pace.step(ms(1000), 30), Some(Duration::MAX));
        assert_eq!(pace.step(ms(1016), 30), None);
        assert!(take_requested_frame().is_some());
        assert_eq!(pace.step(ms(1033), 30), Some(ms(33)));
        assert_eq!(pace.step(ms(1034), 0), Some(ms(1)));
        assert!(take_requested_frame().is_none());
    }

    #[test]
    fn the_next_frame_is_not_too_early() {
        let mut pace = Pace::default();
        // Drawn some time before it gets presented.
        let presented = get_monotonic_time() + Duration::from_millis(500);
        pace.step(presented, 30);
        let before = Instant::now();
        pace.request_next(30);
        let wait = take_requested_frame().unwrap() - before;
        assert!(wait > interval(30) + Duration::from_millis(400));
    }
}

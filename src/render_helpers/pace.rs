//! Rate limiting of things that don't need to follow the full frame rate of the display.

use std::cell::Cell;
use std::time::{Duration, Instant};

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
        let wait = interval(max_fps).saturating_sub(since);
        if !wait.is_zero() {
            request_frame(Instant::now() + wait);
            return None;
        }
        self.last = Some(now);
        Some(since)
    }

    /// Asks for a frame in time for the next step.
    pub fn request_next(&self, max_fps: u8) {
        request_frame(Instant::now() + interval(max_fps));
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
}

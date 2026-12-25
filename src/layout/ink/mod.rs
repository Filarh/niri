//! Wet paint on the canvas behind the windows of a workspace, driven by the sound that they make.
//!
//! The canvas is below all windows, so the paint is only kept where nothing covers it: see
//! [`Visible`]. With nothing to show this costs nothing, and doesn't ask for frames.

mod pool;
mod source;

use std::cell::RefCell;
use std::time::Duration;

use fastrand::Rng;
use niri_config::LevelMeter;
use smithay::utils::{Logical, Point, Rectangle, Size};

use self::pool::{Pool, CREEP, THIN};
use self::source::{Palette, Spill};
pub use self::source::{Sound, Source};
use crate::render_helpers::ink::{InkCanvas, InkRenderElement, Look, Stamp};
use crate::render_helpers::pace::{interval, Pace};
use crate::render_helpers::renderer::NiriRenderer;
use crate::utils::visible::Visible;

/// Longest step, unless the pace is slower; after a longer pause the paint has dried unseen.
const MAX_STEP: Duration = Duration::from_millis(250);

/// Height of the strips that the paint is drawn in, in logical pixels: lower ones follow it more
/// closely, but there are more of them.
const STRIP: f64 = 32.;

/// A window as seen by the paint below it.
pub struct Player<'a> {
    pub source: &'a mut Source,
    pub geometry: Rectangle<f64, Logical>,
    /// How far in from its edges the window lets the canvas through.
    pub edge: f64,
    pub sound: Sound<'a>,
}

#[derive(Debug)]
pub struct Ink {
    pool: Pool,
    rng: Rng,
    pace: Pace,
    /// Where the paint is drawn: the visible canvas, and a bit under the edges of the windows.
    shown: Visible,
    canvas: RefCell<InkCanvas>,
}

impl Ink {
    pub fn new() -> Self {
        Self {
            pool: Pool::default(),
            rng: Rng::new(),
            pace: Pace::default(),
            shown: Visible::default(),
            canvas: RefCell::default(),
        }
    }

    /// Whether there's paint, which asks for the frames it needs by itself.
    pub fn is_wet(&self) -> bool {
        !self.pool.is_empty()
    }

    pub fn update_shaders(&mut self) {
        self.canvas.get_mut().damage_all();
    }

    /// Drags the paint along with the pointer.
    pub fn stir(&mut self, from: Point<f64, Logical>, to: Point<f64, Logical>) {
        self.pool.stir(from, to);
    }

    pub fn update(
        &mut self,
        config: &LevelMeter,
        now: Duration,
        view: Size<f64, Logical>,
        players: &mut [Player],
    ) {
        let playing = !config.off
            && players
                .iter()
                .any(|player| player.source.has_news(player.sound.serial));
        if !playing && self.pool.is_empty() {
            return;
        }

        let Some(step) = self.pace.step(now, config.max_fps) else {
            return;
        };
        let dt = if step > MAX_STEP.max(interval(config.max_fps) * 2) {
            self.pool.clear();
            0.
        } else {
            step.as_secs_f64()
        };

        let was_empty = self.pool.is_empty();
        let view = Rectangle::from_size(view);
        let canvas = Visible::new(view, players.iter().map(|player| player.geometry));
        self.shown = Visible::new(view, players.iter().filter_map(Player::cover));
        self.pool.advance(dt, &canvas);

        if playing {
            let mut to = Spill {
                pool: &mut self.pool,
                rng: &mut self.rng,
                canvas: &canvas,
                palette: Palette {
                    size: config.blot_size,
                    reach: config.reach,
                    low: config.low_color,
                    high: config.high_color,
                    peak: config.peak_color,
                },
            };
            for player in players.iter_mut() {
                let (window, sound) = (player.geometry, player.sound);
                player.source.spill(dt, window, sound, &mut to);
            }
        }

        if !self.pool.is_empty() {
            self.pace.request_next(config.max_fps);
        } else if was_empty {
            return;
        }

        let blots = self.pool.blots();
        let areas: Vec<_> = blots.iter().map(|blot| blot.area()).collect();
        let parts = self.shown.around(&areas);
        let strips = self.shown.strips(&areas, STRIP);
        let stamps = blots.iter().map(|blot| Stamp {
            center: blot.pos,
            axis: blot.axis(),
            radius: blot.radius,
            stretch: blot.stretch(),
            reach: pool::REACH,
            thickness: blot.thickness as f32,
            color: blot.color,
            seed: blot.seed,
            uneven: blot.uneven(),
        });
        let look = Look {
            thin: THIN,
            creep: CREEP as f32,
        };
        self.canvas
            .get_mut()
            .update(view.size, look, parts, strips, stamps);
    }

    pub fn render(
        &self,
        config: &LevelMeter,
        renderer: &mut impl NiriRenderer,
        view: Size<f64, Logical>,
        scale: f64,
    ) -> Option<InkRenderElement> {
        // The element stays while there can be paint, see [`InkRenderElement`].
        if config.off && self.pool.is_empty() {
            return None;
        }
        let renderer = renderer.as_gles_renderer();
        Some(self.canvas.borrow_mut().render(renderer, view, scale))
    }
}

impl Player<'_> {
    /// The part of the window that nothing shows through.
    fn cover(&self) -> Option<Rectangle<f64, Logical>> {
        let size = self.geometry.size - Size::from((self.edge, self.edge)).upscale(2.);
        let loc = self.geometry.loc + Point::from((self.edge, self.edge));
        (size.w > 0. && size.h > 0.).then(|| Rectangle::new(loc, size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(ink: &mut Ink, now: u64, level: f32, window: Rectangle<f64, Logical>) {
        let mut source = Source::default();
        let mut players = [Player {
            source: &mut source,
            geometry: window,
            edge: 10.,
            sound: Sound {
                serial: now as u32 + 1,
                level,
                profile: &[],
            },
        }];
        let view = Size::from((1000., 600.));
        let now = Duration::from_millis(1000 + now);
        ink.update(&LevelMeter::default(), now, view, &mut players);
    }

    #[test]
    fn a_window_over_everything_leaves_nothing_to_paint() {
        let mut ink = Ink::new();
        let view = Rectangle::from_size(Size::from((1000., 600.)));
        for i in 0..10 {
            play(&mut ink, i * 40, 0.9, view);
            assert!(ink.pool.is_empty());
        }
    }

    #[test]
    fn paint_dries_after_the_music_and_a_long_pause_clears_it() {
        let window = Rectangle::new(Point::from((300., 150.)), Size::from((400., 300.)));
        let mut ink = Ink::new();
        play(&mut ink, 0, 0.9, window);
        play(&mut ink, 40, 0.9, window);
        assert!(!ink.pool.is_empty());
        for i in 2..100 {
            play(&mut ink, i * 40, 0., window);
        }
        assert!(ink.pool.is_empty());

        play(&mut ink, 4040, 0.9, window);
        assert!(!ink.pool.is_empty());
        play(&mut ink, 60_000, 0., window);
        assert!(ink.pool.is_empty());
    }

    #[test]
    fn a_level_that_got_stuck_runs_dry() {
        let window = Rectangle::new(Point::from((300., 150.)), Size::from((400., 300.)));
        let mut ink = Ink::new();
        let mut source = Source::default();
        for i in 0..200 {
            let mut players = [Player {
                source: &mut source,
                geometry: window,
                edge: 10.,
                sound: Sound {
                    serial: 1,
                    level: 0.9,
                    profile: &[],
                },
            }];
            let now = Duration::from_millis(1000 + i * 40);
            let view = Size::from((1000., 600.));
            ink.update(&LevelMeter::default(), now, view, &mut players);
            assert!(i > 0 || !ink.pool.is_empty());
        }
        assert!(ink.pool.is_empty());
    }
}

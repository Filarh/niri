//! Wet paint on the canvas behind the windows of a workspace, driven by the sound that they make.
//!
//! The canvas is below all windows. Every window tells which parts of it nothing shows through, and
//! [`Visible`] is what's left: paint only runs, lives and gets drawn there, also behind a
//! translucent window. With nothing to show this costs nothing, and doesn't ask for frames.

mod outlet;
mod pool;
mod source;

use std::cell::RefCell;
use std::time::Duration;

use fastrand::Rng;
use niri_config::{LevelMeter, LevelMeterFlow};
use smithay::utils::{Logical, Point, Rectangle, Size};

pub use self::outlet::has_opening;
use self::pool::{Pool, CREEP, THIN};
use self::source::{Placement, Push, Spill};
pub use self::source::{Sound, Source};
use crate::render_helpers::canvas_relief::Relief;
use crate::render_helpers::ink::{InkCanvas, InkRenderElement, Look, Stamp};
use crate::render_helpers::pace::Pace;
use crate::render_helpers::renderer::NiriRenderer;
use crate::utils::visible::Visible;

/// Height of the strips that the paint is drawn in, in logical pixels: lower ones follow it more
/// closely, but there are more of them.
const STRIP: f64 = 32.;

/// A window as seen by the paint below it.
pub struct Player<'a> {
    pub source: &'a mut Source,
    pub geometry: Rectangle<f64, Logical>,
    /// The parts of the canvas that the window hides.
    pub covers: Vec<Rectangle<f64, Logical>>,
    pub sound: Sound<'a>,
}

#[derive(Debug)]
pub struct Ink {
    pool: Pool,
    rng: Rng,
    pace: Pace,
    canvas: RefCell<InkCanvas>,
}

impl Ink {
    pub fn new() -> Self {
        Self {
            pool: Pool::default(),
            rng: Rng::new(),
            pace: Pace::default(),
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
        relief: Option<&Relief>,
        players: &mut [Player],
    ) {
        // Without any paint it is paused.
        let playing = !config.off
            && config.amount > 0.
            && players
                .iter()
                .any(|player| player.source.has_news(player.sound.serial));
        if !playing && self.pool.is_empty() {
            return;
        }

        let Some(step) = self.pace.step(now, config.max_fps) else {
            return;
        };
        let dt = step.as_secs_f64();

        let was_empty = self.pool.is_empty();
        let canvas = Visible::new(
            Rectangle::from_size(view),
            players
                .iter()
                .flat_map(|player| player.covers.iter().copied()),
        );
        let grooves = relief.map(|relief| (&*relief.grooves, config.winding));
        // Time goes by faster for the paint: it gets as far, and dries when it's there.
        self.pool.advance(dt * config.speed, &canvas, view, grooves);

        if playing {
            let mut to = Spill {
                pool: &mut self.pool,
                rng: &mut self.rng,
                canvas: &canvas,
                push: Push {
                    size: config.blot_size,
                    reach: config.reach,
                    farthest: config.max_distance.unwrap_or(f64::MAX),
                    amount: config.amount,
                },
                placement: Placement {
                    by_room: config.flow == LevelMeterFlow::Auto,
                    flipped: config.flip,
                },
                lanes: false,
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
        let areas: Vec<_> = blots.iter().map(|blot| blot.bounds()).collect();
        let parts = canvas.around(&areas);
        let strips = canvas.strips(&areas, STRIP);
        let stamps = blots.iter().map(|blot| Stamp {
            center: blot.pos,
            axis: blot.axis(),
            radius: blot.radius,
            stretch: blot.stretch(),
            reach: pool::REACH,
            thickness: blot.thickness as f32,
            pigment: [blot.pigment.pitch, blot.pigment.heat],
            wetness: blot.wetness() as f32,
            seed: blot.seed,
            uneven: blot.uneven(),
        });
        let look = Look {
            thin: THIN,
            creep: CREEP as f32,
            colors: [
                config.low_color,
                config.high_color,
                config.peak_color,
                config.deep_color(),
            ]
            .map(|color| [color.r, color.g, color.b]),
        };
        self.canvas
            .get_mut()
            .update(view, look, relief, parts, strips, stamps);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn play(ink: &mut Ink, now: u64, level: f32, window: Rectangle<f64, Logical>) {
        let mut source = Source::default();
        let mut players = [Player {
            source: &mut source,
            geometry: window,
            covers: vec![window],
            sound: Sound {
                serial: now as u32 + 1,
                level,
                profile: &[],
            },
        }];
        let view = Size::from((1000., 600.));
        let now = Duration::from_millis(1000 + now);
        ink.update(&LevelMeter::default(), now, view, None, &mut players);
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
    fn paint_goes_on_behind_a_translucent_window() {
        let mut ink = Ink::new();
        let window = Rectangle::new(Point::from((100., 100.)), Size::from((300., 400.)));
        let mut source = Source::default();
        let mut paint = |hides: bool| {
            // Another window fills everything next to it.
            let other = Rectangle::new(Point::from((410., 0.)), Size::from((590., 600.)));
            let mut other_source = Source::default();
            for i in 0..40 {
                let sound = |serial| Sound {
                    serial,
                    level: if i % 5 == 0 { 1. } else { 0.1 },
                    profile: &[],
                };
                let mut players = [
                    Player {
                        source: &mut source,
                        geometry: window,
                        covers: vec![window],
                        sound: sound(i + 1 + 100 * u32::from(hides)),
                    },
                    Player {
                        source: &mut other_source,
                        geometry: other,
                        covers: if hides { vec![other] } else { vec![] },
                        sound: sound(0),
                    },
                ];
                let now = Duration::from_millis(1000 + u64::from(i) * 42)
                    + Duration::from_secs(100) * u32::from(hides);
                let view = Size::from((1000., 600.));
                ink.update(&LevelMeter::default(), now, view, None, &mut players);
            }
            let far = |blot: &&pool::Blot| blot.pos.x > 600.;
            ink.pool.blots().iter().find(far).copied()
        };
        assert!(paint(false).is_some());
        assert_eq!(paint(true), None);
    }

    #[test]
    fn paint_dries_after_the_music_and_a_long_pause_clears_it() {
        let window = Rectangle::new(Point::from((300., 150.)), Size::from((400., 300.)));
        let mut ink = Ink::new();
        play(&mut ink, 0, 0.9, window);
        play(&mut ink, 40, 0.9, window);
        assert!(!ink.pool.is_empty());
        for i in 2..250 {
            play(&mut ink, i * 40, 0., window);
        }
        assert!(ink.pool.is_empty());

        play(&mut ink, 10_040, 0.9, window);
        assert!(!ink.pool.is_empty());
        play(&mut ink, 60_000, 0., window);
        assert!(ink.pool.is_empty());
    }

    #[test]
    fn without_any_paint_it_is_paused() {
        let config = LevelMeter {
            amount: 0.,
            ..Default::default()
        };
        let window = Rectangle::new(Point::from((300., 150.)), Size::from((400., 300.)));
        let mut source = Source::default();
        let mut players = [Player {
            source: &mut source,
            geometry: window,
            covers: vec![window],
            sound: Sound {
                serial: 1,
                level: 0.9,
                profile: &[],
            },
        }];
        let mut ink = Ink::new();
        let view = Size::from((1000., 600.));
        ink.update(&config, Duration::from_secs(1), view, None, &mut players);
        assert!(ink.pool.is_empty());
    }

    #[test]
    fn a_level_that_got_stuck_runs_dry() {
        let window = Rectangle::new(Point::from((300., 150.)), Size::from((400., 300.)));
        let mut ink = Ink::new();
        let mut source = Source::default();
        for i in 0..300 {
            let mut players = [Player {
                source: &mut source,
                geometry: window,
                covers: vec![window],
                sound: Sound {
                    serial: 1,
                    level: 0.9,
                    profile: &[],
                },
            }];
            let now = Duration::from_millis(1000 + i * 40);
            let view = Size::from((1000., 600.));
            ink.update(&LevelMeter::default(), now, view, None, &mut players);
            assert!(i > 0 || !ink.pool.is_empty());
        }
        assert!(ink.pool.is_empty());
    }
}

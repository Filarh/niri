//! Wet paint on the canvas behind the windows of a workspace, driven by the sound that they make.
//!
//! The canvas is below all windows. Every window tells which parts of it nothing shows through, and
//! [`Visible`] is what's left: paint only runs, lives and gets drawn there, also behind a
//! translucent window. With nothing to show this costs nothing, and doesn't ask for frames.

mod film;
mod outlet;
mod source;

use std::cell::RefCell;
use std::time::Duration;

use niri_config::{LevelMeter, LevelMeterFlow};
use smithay::utils::{Logical, Point, Rectangle, Size};

use self::film::{Film, CELL, CREEP, THIN};
pub use self::outlet::has_opening;
pub use self::source::{Hit, Sound, Source, HITS};
use self::source::{Measure, Placement, Spill};
use crate::render_helpers::canvas_relief::Relief;
use crate::render_helpers::ink::{InkCanvas, InkRenderElement, Look, Paint};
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
    film: Film,
    /// How many hits there were.
    gushes: u32,
    pace: Pace,
    canvas: RefCell<InkCanvas>,
}

impl Ink {
    pub fn new() -> Self {
        Self {
            film: Film::default(),
            gushes: 0,
            pace: Pace::default(),
            canvas: RefCell::default(),
        }
    }

    /// Whether there's paint, which asks for the frames it needs by itself.
    pub fn is_wet(&self) -> bool {
        !self.film.is_empty()
    }

    pub fn update_shaders(&mut self) {
        self.canvas.get_mut().damage_all();
    }

    /// Drags the paint along with the pointer.
    pub fn stir(&mut self, from: Point<f64, Logical>, to: Point<f64, Logical>) {
        self.film.stir(from, to);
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
        if !playing && self.film.is_empty() {
            return;
        }

        let Some(step) = self.pace.step(now, config.max_fps) else {
            return;
        };
        let dt = step.as_secs_f64();

        let was_empty = self.film.is_empty();
        let canvas = Visible::new(
            Rectangle::from_size(view),
            players
                .iter()
                .flat_map(|player| player.covers.iter().copied()),
        );
        let grooves = relief.map(|relief| (&*relief.grooves, config.winding));
        self.film.set_canvas(view, &canvas);
        // Time goes by faster for the paint: it gets as far, and dries when it's there.
        self.film.advance(dt * config.speed, view, grooves);

        if playing {
            let mut to = Spill {
                film: &mut self.film,
                gushes: &mut self.gushes,
                canvas: &canvas,
                measure: Measure {
                    size: config.blot_size,
                    reach: config.reach,
                    farthest: config.max_distance.unwrap_or(f64::MAX),
                    amount: config.amount,
                    speed: config.speed,
                },
                placement: Placement {
                    by_room: config.flow == LevelMeterFlow::Auto,
                    flipped: config.flip,
                },
            };
            for player in players.iter_mut() {
                let (window, sound) = (player.geometry, player.sound);
                player.source.spill(dt, window, sound, &mut to);
            }
        }

        if !self.film.is_empty() {
            self.pace.request_next(config.max_fps);
        } else if was_empty {
            return;
        }

        let areas = self.film.areas();
        let (columns, rows) = self.film.size();
        let paint = Paint {
            parts: canvas.around(&areas).collect(),
            strips: canvas.strips(&areas, STRIP).collect(),
            areas,
            grid: Size::from((columns as i32, rows as i32)),
            cell: CELL,
            texels: self.film.texels().collect(),
        };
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
        self.canvas.get_mut().update(view, look, relief, paint);
    }

    pub fn render(
        &self,
        config: &LevelMeter,
        renderer: &mut impl NiriRenderer,
        view: Size<f64, Logical>,
        scale: f64,
    ) -> Option<InkRenderElement> {
        // The element stays while there can be paint, see [`InkRenderElement`].
        if config.off && self.film.is_empty() {
            return None;
        }
        let renderer = renderer.as_gles_renderer();
        Some(self.canvas.borrow_mut().render(renderer, view, scale))
    }
}

#[cfg(test)]
mod tests;

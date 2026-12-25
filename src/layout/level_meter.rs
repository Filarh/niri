use std::iter::zip;

use niri_config::{CornerRadius, LevelMeterStyle};
use niri_ipc::BorderDrop;
use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::render_helpers::level_meter::{LevelMeterRenderElement, Visual, DROPS_LEN, PROFILE_LEN};
use crate::render_helpers::renderer::NiriRenderer;

/// Level meter around a window, shown while the window's level is above zero.
///
/// It is drawn outside the window like the focus ring, so it takes no space in the layout, and it
/// draws nothing at all at level zero.
#[derive(Debug)]
pub struct LevelMeter {
    rects: Vec<Rectangle<f64, Logical>>,
    shaders: Vec<LevelMeterRenderElement>,
    level: f32,
    strokes: [Stroke; PROFILE_LEN],
    config: niri_config::LevelMeter,
}

/// How far out strokes flick away at most, relative to the glow width. Matches lay_stroke() in
/// level_meter.frag.
const PAINT_REACH: f64 = 1.8;

/// Rise of a value that makes the brush come down for a new stroke.
const NEW_STROKE: f32 = 0.12;

/// Fall of a value that lifts the brush, so that it can come down again.
const LIFT_BRUSH: f32 = 0.06;

/// Number of stroke shapes before they repeat; each stretch of the outline has its own.
const SHAPES: u8 = 61;

/// A brush stroke on its stretch of the outline.
///
/// The paint follows the value, while the shape stays the same until the next beat, when a new stroke
/// comes down. This keeps no time of its own: with no new values, nothing changes.
#[derive(Debug, Default, Clone, Copy)]
struct Stroke {
    seed: u8,
    /// Lowest value since the brush was lifted, or highest value since it came down.
    extreme: f32,
    down: bool,
}

impl Stroke {
    /// Advances to a value in [0, 1], and returns what the shader takes: seed plus value.
    fn advance(&mut self, value: f32) -> f32 {
        if self.down {
            self.extreme = self.extreme.max(value);
            if value < self.extreme - LIFT_BRUSH {
                self.down = false;
                self.extreme = value;
            }
        } else {
            self.extreme = self.extreme.min(value);
            if self.extreme + NEW_STROKE < value {
                self.down = true;
                self.extreme = value;
                self.seed = (self.seed + 1) % SHAPES;
            }
        }
        f32::from(self.seed) + value.clamp(0., 0.999)
    }
}

impl LevelMeter {
    pub fn new(config: niri_config::LevelMeter) -> Self {
        Self {
            rects: Vec::new(),
            shaders: Vec::new(),
            level: 0.,
            strokes: Default::default(),
            config,
        }
    }

    pub fn update_config(&mut self, config: niri_config::LevelMeter) {
        self.config = config;
    }

    pub fn update_shaders(&mut self) {
        for elem in &mut self.shaders {
            elem.damage_all();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_render_elements(
        &mut self,
        win_size: Size<f64, Logical>,
        level: f32,
        peak: f32,
        profile: &[f32],
        drops: &[BorderDrop],
        radius: CornerRadius,
        scale: f64,
        alpha: f32,
    ) {
        self.level = level;
        if self.config.off || level <= 0. {
            return;
        }

        let ceil = |logical: f64| (logical * scale).ceil() / scale;

        // Everything ends up aligned to physical pixels, like for the focus ring and shadow.
        let width = ceil(self.config.width);
        let glow_width = ceil(self.config.glow_width);
        // How far out the meter draws.
        let reach = match self.config.style {
            LevelMeterStyle::Arc => width,
            // Only as far as the current paint and drops go: whatever the meter overlaps gets redrawn
            // with it, including background effects of neighboring windows.
            LevelMeterStyle::Glow => {
                let max_reach = glow_width * PAINT_REACH + ceil(self.config.splatter_distance);
                f64::min(
                    max_reach,
                    ceil(paint_reach(glow_width, level, profile, drops)),
                )
            }
        };
        let radius = radius.fit_to(win_size.w as f32, win_size.h as f32);

        // Only draw the ring around the window, and the window corners which it rounds. Painted
        // edges also let the meter through between the corners.
        let painted_reach = if radius.painted {
            ceil(f64::from(radius.painted_reach()))
        } else {
            0.
        };
        let top_left = ceil(f64::from(radius.top_left));
        let top_right = f64::min(win_size.w - top_left, ceil(f64::from(radius.top_right)));
        let bottom_left = f64::min(win_size.h - top_left, ceil(f64::from(radius.bottom_left)));
        let bottom_right = f64::min(
            win_size.h - top_right,
            f64::min(
                win_size.w - bottom_left,
                ceil(f64::from(radius.bottom_right)),
            ),
        );

        let window_geo = Rectangle::from_size(win_size);
        let corners = [
            Rectangle::new(Point::from((0., 0.)), Size::from((top_left, top_left))),
            Rectangle::new(
                Point::from((win_size.w - top_right, 0.)),
                Size::from((top_right, top_right)),
            ),
            Rectangle::new(
                Point::from((win_size.w - bottom_right, win_size.h - bottom_right)),
                Size::from((bottom_right, bottom_right)),
            ),
            Rectangle::new(
                Point::from((0., win_size.h - bottom_left)),
                Size::from((bottom_left, bottom_left)),
            ),
        ];
        let inside = if radius.painted {
            let reach = painted_reach.min(win_size.w / 2.).min(win_size.h / 2.);
            vec![Rectangle::new(
                Point::from((reach, reach)),
                win_size - Size::from((reach, reach)).upscale(2.),
            )]
        } else {
            window_geo.subtract_rects(corners)
        };

        let outer = Rectangle::new(
            Point::from((-reach, -reach)),
            win_size + Size::from((reach, reach)).upscale(2.),
        );
        self.rects = outer.subtract_rects(inside);
        self.shaders.resize_with(self.rects.len(), Default::default);

        let mut profile = resample_profile(profile, level);
        for (stroke, value) in zip(&mut self.strokes, &mut profile) {
            *value = stroke.advance(*value);
        }

        let visual = Visual {
            style: self.config.style,
            width: width as f32,
            glow_width: glow_width as f32,
            level,
            peak,
            profile,
            drops: pack_drops(drops),
            low_color: self.config.low_color,
            high_color: self.config.high_color,
            peak_color: self.config.peak_color,
        };

        for (shader, rect) in zip(&mut self.shaders, &self.rects) {
            shader.update(
                rect.size,
                Rectangle::new(rect.loc.upscale(-1.), win_size),
                radius,
                visual,
                scale as f32,
                alpha,
            );
        }
    }

    pub fn render(
        &self,
        renderer: &mut impl NiriRenderer,
        location: Point<f64, Logical>,
        push: &mut dyn FnMut(LevelMeterRenderElement),
    ) {
        if self.config.off || self.level <= 0. {
            return;
        }

        if !LevelMeterRenderElement::has_shader(renderer) {
            return;
        }

        for (shader, rect) in zip(&self.shaders, &self.rects) {
            push(shader.clone().with_location(location + rect.loc));
        }
    }

    pub fn is_off(&self) -> bool {
        self.config.off
    }
}

/// How far out from the window the strokes and the drops are visible.
fn paint_reach(glow_width: f64, level: f32, profile: &[f32], drops: &[BorderDrop]) -> f64 {
    let max_profile = if profile.is_empty() {
        level
    } else {
        profile.iter().copied().fold(0., f32::max)
    };
    // Like the width of a full stroke in the shader.
    let strokes = glow_width * PAINT_REACH * f64::from(max_profile.clamp(0., 1.)).powf(0.8);

    let drops = drops
        .iter()
        .take(DROPS_LEN)
        .filter(|drop| drop.alpha > 0.)
        // With the smaller ones next to them.
        .map(|drop| drop.distance + drop.size * 3.)
        .fold(0., f64::max);

    // Leave room for anti-aliasing.
    f64::max(strokes, drops) + 2.
}

/// Resamples a profile of any length to the shader's fixed number of values, each for an equal
/// stretch of the outline. An empty profile follows the level evenly.
fn resample_profile(profile: &[f32], level: f32) -> [f32; PROFILE_LEN] {
    let n = profile.len();
    if n == 0 {
        return [level; PROFILE_LEN];
    }
    if n == PROFILE_LEN {
        let mut rv = [0.; PROFILE_LEN];
        rv.copy_from_slice(profile);
        return rv;
    }

    // Linear interpolation around the closed outline, between the middles of the stretches.
    std::array::from_fn(|i| {
        let pos = ((i as f32 + 0.5) * n as f32 / PROFILE_LEN as f32 - 0.5).rem_euclid(n as f32);
        let a = pos.floor() as usize % n;
        let b = (a + 1) % n;
        let t = pos.fract();
        profile[a] * (1. - t) + profile[b] * t
    })
}

/// Packs drops into the shader's fixed number of slots, unused ones fully transparent.
fn pack_drops(drops: &[BorderDrop]) -> [[f32; 8]; DROPS_LEN] {
    let mut rv = [[0.; 8]; DROPS_LEN];
    for (slot, drop) in zip(&mut rv, drops) {
        *slot = [
            drop.position,
            drop.distance,
            drop.size,
            drop.alpha,
            drop.base,
            drop.neck,
            0.,
            0.,
        ]
        .map(|v| v as f32);
    }
    rv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reach_follows_what_is_drawn() {
        let quiet = paint_reach(16., 0.5, &[], &[]);
        assert!(quiet < 16. * PAINT_REACH);
        assert_eq!(
            paint_reach(16., 0.5, &[0., 1.], &[]),
            16. * PAINT_REACH + 2.
        );

        let mut drop = BorderDrop {
            position: 0.,
            distance: 30.,
            size: 4.,
            alpha: 1.,
            base: 0.,
            neck: 0.,
        };
        assert_eq!(paint_reach(16., 0.5, &[], &[drop]), 44.);
        drop.alpha = 0.;
        assert_eq!(paint_reach(16., 0.5, &[], &[drop]), quiet);
    }

    #[test]
    fn a_beat_brings_a_new_stroke_and_nothing_else_does() {
        let mut stroke = Stroke::default();
        let seed = |v: f32| v.floor();

        let first = stroke.advance(0.8);
        // The same value again draws the same, however often it is asked for.
        assert_eq!(stroke.advance(0.8), first);
        // Neither do small changes and the decay bring a new one.
        for value in [0.85, 0.82, 0.6, 0.4, 0.45] {
            assert_eq!(seed(stroke.advance(value)), seed(first));
        }
        assert_ne!(seed(stroke.advance(0.9)), seed(first));
    }
}

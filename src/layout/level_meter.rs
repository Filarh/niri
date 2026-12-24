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
    config: niri_config::LevelMeter,
}

impl LevelMeter {
    pub fn new(config: niri_config::LevelMeter) -> Self {
        Self {
            rects: Vec::new(),
            shaders: Vec::new(),
            level: 0.,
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
            // Only as far as the current glow and drops go: whatever the meter overlaps gets redrawn
            // with it, including background effects of neighboring windows.
            LevelMeterStyle::Glow => {
                let max_reach = glow_width + ceil(self.config.splatter_distance);
                f64::min(
                    max_reach,
                    ceil(glow_reach(glow_width, level, profile, drops)),
                )
            }
        };
        let radius = radius.fit_to(win_size.w as f32, win_size.h as f32);

        // Only draw the ring around the window, and the window corners which it rounds.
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
        let inside = window_geo.subtract_rects(corners);

        let outer = Rectangle::new(
            Point::from((-reach, -reach)),
            win_size + Size::from((reach, reach)).upscale(2.),
        );
        self.rects = outer.subtract_rects(inside);
        self.shaders.resize_with(self.rects.len(), Default::default);

        let visual = Visual {
            style: self.config.style,
            width: width as f32,
            glow_width: glow_width as f32,
            level,
            peak,
            profile: resample_profile(profile, level),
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

/// How far out from the window the glow and the ink drops are visible.
fn glow_reach(glow_width: f64, level: f32, profile: &[f32], drops: &[BorderDrop]) -> f64 {
    let max_profile = if profile.is_empty() {
        level
    } else {
        profile.iter().copied().fold(0., f32::max)
    };
    // The shader's interpolation overshoots the values by up to an eighth.
    let glow = glow_width * f64::from((max_profile * 1.125).clamp(0., 1.));

    let drops = drops
        .iter()
        .take(DROPS_LEN)
        .filter(|drop| drop.alpha > 0.)
        // Drops bulge a bit where they join their neck.
        .map(|drop| drop.distance + drop.size * 1.25)
        .fold(0., f64::max);

    // Leave room for anti-aliasing.
    f64::max(glow, drops) + 1.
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
        assert_eq!(glow_reach(16., 0.5, &[], &[]), 10.);
        assert_eq!(glow_reach(16., 0.5, &[0., 1.], &[]), 17.);

        let mut drop = BorderDrop {
            position: 0.,
            distance: 30.,
            size: 4.,
            alpha: 1.,
            base: 0.,
            neck: 0.,
        };
        assert_eq!(glow_reach(16., 0.5, &[], &[drop]), 36.);
        drop.alpha = 0.;
        assert_eq!(glow_reach(16., 0.5, &[], &[drop]), 10.);
    }
}

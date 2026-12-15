use std::iter::zip;

use niri_config::CornerRadius;
use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::render_helpers::level_meter::LevelMeterRenderElement;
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
            Point::from((-width, -width)),
            win_size + Size::from((width, width)).upscale(2.),
        );
        self.rects = outer.subtract_rects(inside);
        self.shaders.resize_with(self.rects.len(), Default::default);

        for (shader, rect) in zip(&mut self.shaders, &self.rects) {
            shader.update(
                rect.size,
                Rectangle::new(rect.loc.upscale(-1.), win_size),
                radius,
                width as f32,
                level,
                peak,
                self.config.low_color,
                self.config.high_color,
                self.config.peak_color,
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

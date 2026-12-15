use std::collections::HashMap;
use std::rc::Rc;

use glam::{Mat3, Vec2};
use niri_config::{Color, CornerRadius, LevelMeterStyle};
use smithay::backend::renderer::element::{Element, Id, Kind, RenderElement, UnderlyingStorage};
use smithay::backend::renderer::gles::{GlesError, GlesFrame, GlesRenderer, Uniform};
use smithay::backend::renderer::utils::{CommitCounter, DamageSet, OpaqueRegions};
use smithay::gpu_span_location;
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform};

use super::renderer::NiriRenderer;
use super::shader_element::ShaderRenderElement;
use super::shaders::{mat3_uniform, ProgramType, Shaders};
use crate::backend::tty::{TtyFrame, TtyRenderer, TtyRendererError};
use crate::render_helpers::renderer::AsGlesFrame as _;

/// Uniform names of the glow width profile, four values each.
pub const PROFILE_NAMES: [&str; PROFILE_LEN / 4] = [
    "profile0", "profile1", "profile2", "profile3", "profile4", "profile5",
];

/// Uniform names of the spikes.
pub const SPIKE_NAMES: [&str; SPIKES_LEN] = [
    "spike0", "spike1", "spike2", "spike3", "spike4", "spike5", "spike6", "spike7",
];

/// Renders a part of a level meter around a window.
///
/// With the glow style, it draws a glow around the window whose width varies along the outline,
/// with ink spikes bursting out of it. With the arc style, it lights up the window outline from
/// its bottom center along both sides, in proportion to the level.
#[derive(Debug, Clone)]
pub struct LevelMeterRenderElement {
    inner: ShaderRenderElement,
    params: Parameters,
}

/// Number of glow width values along the outline that the shader takes.
pub const PROFILE_LEN: usize = 24;

/// Number of ink spikes that the shader draws at most.
pub const SPIKES_LEN: usize = 8;

/// What the meter shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Visual {
    pub style: LevelMeterStyle,
    /// Width of the arc style meter.
    pub width: f32,
    /// Widest the glow gets.
    pub glow_width: f32,
    pub level: f32,
    pub peak: f32,
    /// Glow width for equal stretches of the outline from the bottom center clockwise, in [0, 1].
    pub profile: [f32; PROFILE_LEN],
    /// Spikes as position, length, width, alpha.
    pub spikes: [[f32; 4]; SPIKES_LEN],
    pub low_color: Color,
    pub high_color: Color,
    pub peak_color: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Parameters {
    size: Size<f64, Logical>,
    /// Window geometry relative to this element.
    window_geometry: Rectangle<f64, Logical>,
    window_corner_radius: CornerRadius,
    visual: Visual,
    // Should only be used for visual improvements, i.e. anti-aliasing.
    scale: f32,
    alpha: f32,
}

impl LevelMeterRenderElement {
    pub fn empty() -> Self {
        let inner = ShaderRenderElement::empty(ProgramType::LevelMeter, Kind::Unspecified);
        Self {
            inner,
            params: Parameters {
                size: Default::default(),
                window_geometry: Default::default(),
                window_corner_radius: Default::default(),
                visual: Visual {
                    style: LevelMeterStyle::default(),
                    width: 0.,
                    glow_width: 0.,
                    level: 0.,
                    peak: 0.,
                    profile: [0.; PROFILE_LEN],
                    spikes: [[0.; 4]; SPIKES_LEN],
                    low_color: Default::default(),
                    high_color: Default::default(),
                    peak_color: Default::default(),
                },
                scale: 1.,
                alpha: 1.,
            },
        }
    }

    pub fn damage_all(&mut self) {
        self.inner.damage_all();
    }

    pub fn update(
        &mut self,
        size: Size<f64, Logical>,
        window_geometry: Rectangle<f64, Logical>,
        window_corner_radius: CornerRadius,
        visual: Visual,
        scale: f32,
        alpha: f32,
    ) {
        let params = Parameters {
            size,
            window_geometry,
            window_corner_radius,
            visual,
            scale,
            alpha,
        };
        if self.params == params {
            return;
        }

        self.params = params;
        self.update_inner();
    }

    fn update_inner(&mut self) {
        let Parameters {
            size,
            window_geometry,
            window_corner_radius,
            visual,
            scale,
            alpha,
        } = self.params;

        let area_size = Vec2::new(size.w as f32, size.h as f32);
        let geo_loc = Vec2::new(window_geometry.loc.x as f32, window_geometry.loc.y as f32);
        let geo_size = Vec2::new(window_geometry.size.w as f32, window_geometry.size.h as f32);

        let input_to_geo = Mat3::from_translation(-geo_loc) * Mat3::from_scale(area_size);

        let style = match visual.style {
            LevelMeterStyle::Glow => 0.,
            LevelMeterStyle::Arc => 1.,
        };
        let p = &visual.profile;
        let profile = |i: usize| {
            Uniform::new(
                PROFILE_NAMES[i],
                [p[i * 4], p[i * 4 + 1], p[i * 4 + 2], p[i * 4 + 3]],
            )
        };
        let spike = |i: usize| Uniform::new(SPIKE_NAMES[i], visual.spikes[i]);

        self.inner.update(
            size,
            None,
            scale,
            alpha,
            Rc::new([
                mat3_uniform("input_to_geo", input_to_geo),
                Uniform::new("win_size", geo_size.to_array()),
                Uniform::new("win_radius", <[f32; 4]>::from(window_corner_radius)),
                Uniform::new("style", style),
                Uniform::new("width", visual.width),
                Uniform::new("glow_width", visual.glow_width),
                Uniform::new("level", visual.level),
                Uniform::new("peak", visual.peak),
                Uniform::new("color_low", visual.low_color.to_array_unpremul()),
                Uniform::new("color_high", visual.high_color.to_array_unpremul()),
                Uniform::new("color_peak", visual.peak_color.to_array_unpremul()),
                profile(0),
                profile(1),
                profile(2),
                profile(3),
                profile(4),
                profile(5),
                spike(0),
                spike(1),
                spike(2),
                spike(3),
                spike(4),
                spike(5),
                spike(6),
                spike(7),
            ]),
            HashMap::new(),
        );
    }

    pub fn with_location(mut self, location: Point<f64, Logical>) -> Self {
        self.inner = self.inner.with_location(location);
        self
    }

    pub fn has_shader(renderer: &mut impl NiriRenderer) -> bool {
        Shaders::get(renderer)
            .program(ProgramType::LevelMeter)
            .is_some()
    }
}

impl Default for LevelMeterRenderElement {
    fn default() -> Self {
        Self::empty()
    }
}

impl Element for LevelMeterRenderElement {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner.opaque_regions(scale)
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for LevelMeterRenderElement {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let _span = tracy_client::span!("LevelMeterRenderElement::draw");
        frame.with_gpu_span(
            gpu_span_location!("LevelMeterRenderElement::draw"),
            |frame| {
                RenderElement::<GlesRenderer>::draw(
                    &self.inner,
                    frame,
                    src,
                    dst,
                    damage,
                    opaque_regions,
                    cache,
                )
            },
        )
    }

    fn underlying_storage(&self, renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        self.inner.underlying_storage(renderer)
    }
}

impl<'render> RenderElement<TtyRenderer<'render>> for LevelMeterRenderElement {
    fn draw(
        &self,
        frame: &mut TtyFrame<'_, '_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), TtyRendererError<'render>> {
        let frame = frame.as_gles_frame();
        RenderElement::<GlesRenderer>::draw(self, frame, src, dst, damage, opaque_regions, cache)?;
        Ok(())
    }

    fn underlying_storage(
        &self,
        renderer: &mut TtyRenderer<'render>,
    ) -> Option<UnderlyingStorage<'_>> {
        self.inner.underlying_storage(renderer)
    }
}

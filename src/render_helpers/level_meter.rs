use std::collections::HashMap;
use std::rc::Rc;

use glam::{Mat3, Vec2};
use niri_config::{Color, CornerRadius};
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

/// Renders a part of a level meter around a window.
///
/// The meter lights up the window outline from its bottom center along both sides, in proportion
/// to the level, like a stereo VU meter wrapped around the window.
#[derive(Debug, Clone)]
pub struct LevelMeterRenderElement {
    inner: ShaderRenderElement,
    params: Parameters,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Parameters {
    size: Size<f64, Logical>,
    /// Window geometry relative to this element.
    window_geometry: Rectangle<f64, Logical>,
    window_corner_radius: CornerRadius,
    width: f32,
    level: f32,
    peak: f32,
    low_color: Color,
    high_color: Color,
    peak_color: Color,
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
                width: 0.,
                level: 0.,
                peak: 0.,
                low_color: Default::default(),
                high_color: Default::default(),
                peak_color: Default::default(),
                scale: 1.,
                alpha: 1.,
            },
        }
    }

    pub fn damage_all(&mut self) {
        self.inner.damage_all();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        size: Size<f64, Logical>,
        window_geometry: Rectangle<f64, Logical>,
        window_corner_radius: CornerRadius,
        width: f32,
        level: f32,
        peak: f32,
        low_color: Color,
        high_color: Color,
        peak_color: Color,
        scale: f32,
        alpha: f32,
    ) {
        let params = Parameters {
            size,
            window_geometry,
            window_corner_radius,
            width,
            level,
            peak,
            low_color,
            high_color,
            peak_color,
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
            width,
            level,
            peak,
            low_color,
            high_color,
            peak_color,
            scale,
            alpha,
        } = self.params;

        let area_size = Vec2::new(size.w as f32, size.h as f32);
        let geo_loc = Vec2::new(window_geometry.loc.x as f32, window_geometry.loc.y as f32);
        let geo_size = Vec2::new(window_geometry.size.w as f32, window_geometry.size.h as f32);

        let input_to_geo = Mat3::from_translation(-geo_loc) * Mat3::from_scale(area_size);

        self.inner.update(
            size,
            None,
            scale,
            alpha,
            Rc::new([
                mat3_uniform("input_to_geo", input_to_geo),
                Uniform::new("win_size", geo_size.to_array()),
                Uniform::new("win_radius", <[f32; 4]>::from(window_corner_radius)),
                Uniform::new("width", width),
                Uniform::new("level", level),
                Uniform::new("peak", peak),
                Uniform::new("color_low", low_color.to_array_unpremul()),
                Uniform::new("color_high", high_color.to_array_unpremul()),
                Uniform::new("color_peak", peak_color.to_array_unpremul()),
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

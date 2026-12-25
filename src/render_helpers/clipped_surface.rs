use glam::{Mat3, Vec2};
use niri_config::CornerRadius;
use smithay::backend::renderer::buffer_y_inverted;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::element::{Element, Id, Kind, RenderElement, UnderlyingStorage};
use smithay::backend::renderer::gles::{
    GlesError, GlesFrame, GlesRenderer, GlesTexProgram, Uniform,
};
use smithay::backend::renderer::utils::{CommitCounter, DamageSet, OpaqueRegions};
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size, Transform};

use super::background_effect::{bind_mask, unbind_mask, Header};
use super::damage::{ExtraDamage, ExtraDamageElement};
use super::light::{self, parts, InFront, Material};
use super::renderer::{AsGlesFrame as _, NiriRenderer};
use super::shaders::{mat3_uniform, Shaders};
use crate::backend::tty::{TtyFrame, TtyRenderer, TtyRendererError};

/// How far `oil_text.frag` samples from a pixel, in buffer pixels: splatter lands up to 8 pixels from
/// its letter with a radius of up to 2.
const OIL_TEXT_REACH: f64 = 11.;

#[derive(Debug)]
pub struct ClippedSurfaceRenderElement<R: NiriRenderer> {
    inner: WaylandSurfaceRenderElement<R>,
    program: GlesTexProgram,
    corner_radius: CornerRadius,
    geometry: Rectangle<f64, Logical>,
    scale: f32,
    /// How much text looks painted; needs the program from `oil_text_shader()`.
    oil_text: Option<f32>,
    /// This is a header that blends into the content; needs the program from `header_shader()`.
    header: Option<Header>,
    /// Effects that this must not be lit behind.
    in_front: InFront,
}

#[derive(Debug, Default)]
pub struct RoundedCornerDamage {
    damage: ExtraDamage,
    corner_radius: CornerRadius,
    oil_text: f32,
}

impl<R: NiriRenderer> ClippedSurfaceRenderElement<R> {
    pub fn new(
        elem: WaylandSurfaceRenderElement<R>,
        scale: Scale<f64>,
        geometry: Rectangle<f64, Logical>,
        program: GlesTexProgram,
        corner_radius: CornerRadius,
    ) -> Self {
        Self {
            inner: elem,
            program,
            corner_radius,
            geometry,
            scale: scale.x as f32,
            oil_text: None,
            header: None,
            in_front: InFront::now(),
        }
    }

    pub fn with_oil_text(mut self, oil_text: f32) -> Self {
        self.oil_text = Some(oil_text);
        self
    }

    pub fn with_header(mut self, header: Header) -> Self {
        self.header = Some(header);
        self
    }

    /// Physical distance at which a change of the surface can still be visible.
    fn oil_text_reach(&self, scale: Scale<f64>) -> Option<i32> {
        self.oil_text?;
        let buf_to_physical =
            f64::from(self.inner.geometry(scale).size.w) / self.inner.src().size.w.max(1.);
        Some((OIL_TEXT_REACH * buf_to_physical).ceil() as i32)
    }

    fn compute_uniforms(&self) -> Vec<Uniform<'static>> {
        let scale = Scale::from(f64::from(self.scale));
        let elem_geo = self.inner.geometry(scale);

        let elem_geo_loc = Vec2::new(elem_geo.loc.x as f32, elem_geo.loc.y as f32);
        let elem_geo_size = Vec2::new(elem_geo.size.w as f32, elem_geo.size.h as f32);

        let geo = self.geometry.to_physical_precise_round(scale);
        let geo_loc = Vec2::new(geo.loc.x, geo.loc.y);
        let geo_size = Vec2::new(geo.size.w, geo.size.h);

        let buf_size = self.inner.buffer_size();
        let buf_size = Vec2::new(buf_size.w as f32, buf_size.h as f32);

        let view = self.inner.view();
        let src_loc = Vec2::new(view.src.loc.x as f32, view.src.loc.y as f32);
        let src_size = Vec2::new(view.src.size.w as f32, view.src.size.h as f32);

        let transform = self.inner.transform();
        // HACK: ??? for some reason flipped ones are fine.
        let transform = match transform {
            Transform::_90 => Transform::_270,
            Transform::_270 => Transform::_90,
            x => x,
        };
        let transform_matrix = Mat3::from_translation(Vec2::new(0.5, 0.5))
            * Mat3::from_cols_array(transform.matrix().as_ref())
            * Mat3::from_translation(-Vec2::new(0.5, 0.5));

        let y_invert = if buffer_y_inverted(self.inner.buffer()).unwrap_or(false) {
            Mat3::from_scale(Vec2::new(1., -1.))
        } else {
            Mat3::IDENTITY
        };

        let input_to_geo = transform_matrix * Mat3::from_scale(elem_geo_size / geo_size)
            * Mat3::from_translation((elem_geo_loc - geo_loc) / elem_geo_size)
            // Apply viewporter src.
            * Mat3::from_scale(buf_size / src_size)
            * Mat3::from_translation(-src_loc / buf_size)
            * y_invert;

        let geo_size = (self.geometry.size.w as f32, self.geometry.size.h as f32);

        let mut uniforms = vec![
            Uniform::new("niri_scale", self.scale),
            Uniform::new("geo_size", geo_size),
            Uniform::new("corner_radius", <[f32; 4]>::from(self.corner_radius)),
            mat3_uniform("input_to_geo", input_to_geo),
        ];
        if let Some(oil_text) = self.oil_text {
            uniforms.push(Uniform::new("niri_texel", (1. / buf_size).to_array()));
            uniforms.push(Uniform::new("oil_text", oil_text));
        }
        if let Some(header) = &self.header {
            uniforms.push(Uniform::new("niri_content", 1i32));
            uniforms.push(mat3_uniform("geo_to_content", header.content.geo_to_mask));
            uniforms.push(Uniform::new("header_height", header.height as f32));
        }
        uniforms
    }

    fn set_up(&self, frame: &mut GlesFrame<'_, '_>, lit: bool) -> Result<(), GlesError> {
        if let Some(header) = &self.header {
            bind_mask(frame, &header.content)?;
        }
        let mut uniforms = self.compute_uniforms();
        uniforms.extend(light::uniforms(frame, lit.then_some(Material::Surface)));
        frame.override_default_tex_program(self.program.clone(), uniforms);
        Ok(())
    }

    fn clean_up(&self, frame: &mut GlesFrame<'_, '_>) -> Result<(), GlesError> {
        frame.clear_tex_program_override();
        if self.header.is_some() {
            unbind_mask(frame)?;
        }
        Ok(())
    }

    pub fn header_shader(renderer: &mut R) -> Option<&GlesTexProgram> {
        Shaders::get(renderer).clipped_surface_header.as_ref()
    }

    pub fn shader(renderer: &mut R) -> Option<&GlesTexProgram> {
        Shaders::get(renderer).clipped_surface.as_ref()
    }

    pub fn oil_text_shader(renderer: &mut R) -> Option<&GlesTexProgram> {
        Shaders::get(renderer).clipped_surface_oil_text.as_ref()
    }

    pub fn will_clip(
        elem: &WaylandSurfaceRenderElement<R>,
        scale: Scale<f64>,
        geometry: Rectangle<f64, Logical>,
        corner_radius: CornerRadius,
    ) -> bool {
        let elem_geo = elem.geometry(scale);
        let geo = geometry.to_physical_precise_round(scale);

        if corner_radius == CornerRadius::default() {
            !geo.contains_rect(elem_geo)
        } else {
            let corners = Self::rounded_corners(geometry, corner_radius);
            let corners = corners
                .into_iter()
                .map(|rect| rect.to_physical_precise_up(scale));
            let geo = Rectangle::subtract_rects_many([geo], corners);
            !Rectangle::subtract_rects_many([elem_geo], geo).is_empty()
        }
    }

    /// Areas that aren't fully inside the shape.
    fn rounded_corners(
        geo: Rectangle<f64, Logical>,
        corner_radius: CornerRadius,
    ) -> [Rectangle<f64, Logical>; 4] {
        if corner_radius.painted {
            // All edges are ragged, not only the corners.
            let reach = f64::from(corner_radius.painted_reach());
            let across = Size::from((geo.size.w, reach.min(geo.size.h)));
            let down = Size::from((reach.min(geo.size.w), geo.size.h));
            let to_right = Point::from((geo.size.w - down.w, 0.));
            let to_bottom = Point::from((0., geo.size.h - across.h));
            return [
                Rectangle::new(geo.loc, across),
                Rectangle::new(geo.loc + to_right, down),
                Rectangle::new(geo.loc + to_bottom, across),
                Rectangle::new(geo.loc, down),
            ];
        }

        let top_left = corner_radius.top_left as f64;
        let top_right = corner_radius.top_right as f64;
        let bottom_right = corner_radius.bottom_right as f64;
        let bottom_left = corner_radius.bottom_left as f64;

        [
            Rectangle::new(geo.loc, Size::from((top_left, top_left))),
            Rectangle::new(
                Point::from((geo.loc.x + geo.size.w - top_right, geo.loc.y)),
                Size::from((top_right, top_right)),
            ),
            Rectangle::new(
                Point::from((
                    geo.loc.x + geo.size.w - bottom_right,
                    geo.loc.y + geo.size.h - bottom_right,
                )),
                Size::from((bottom_right, bottom_right)),
            ),
            Rectangle::new(
                Point::from((geo.loc.x, geo.loc.y + geo.size.h - bottom_left)),
                Size::from((bottom_left, bottom_left)),
            ),
        ]
    }
}

impl<R: NiriRenderer> Element for ClippedSurfaceRenderElement<R> {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        // FIXME: radius changes need to cause damage.
        let damage = self.inner.damage_since(scale, commit);

        // Intersect with geometry, since we're clipping by it.
        let mut geo = self.geometry.to_physical_precise_round(scale);
        geo.loc -= self.geometry(scale).loc;
        let reach = self.oil_text_reach(scale).unwrap_or(0);
        damage
            .into_iter()
            .map(|mut rect| {
                // Paint of the changed text also lands around it.
                rect.loc -= Point::from((reach, reach));
                rect.size += Size::from((reach, reach)).upscale(2);
                rect
            })
            .filter_map(|rect| rect.intersection(geo))
            .collect()
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        // Painted text can be translucent anywhere, and a header becomes as translucent as the
        // content.
        if self.oil_text.is_some() || self.header.is_some() {
            return OpaqueRegions::default();
        }

        let regions = self.inner.opaque_regions(scale);

        // Intersect with geometry, since we're clipping by it.
        let mut geo = self.geometry.to_physical_precise_round(scale);
        geo.loc -= self.geometry(scale).loc;
        let regions = regions
            .into_iter()
            .filter_map(|rect| rect.intersection(geo));

        // Subtract the rounded corners.
        if self.corner_radius == CornerRadius::default() {
            regions.collect()
        } else {
            let corners = Self::rounded_corners(self.geometry, self.corner_radius);

            let elem_loc = self.geometry(scale).loc;
            let corners = corners.into_iter().map(|rect| {
                let mut rect = rect.to_physical_precise_up(scale);
                rect.loc -= elem_loc;
                rect
            });

            OpaqueRegions::from_slice(&Rectangle::subtract_rects_many(regions, corners))
        }
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for ClippedSurfaceRenderElement<GlesRenderer> {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let split = self.in_front.split_damage(dst, damage);
        for (lit, damage) in parts(&split, damage) {
            self.set_up(frame, lit)?;
            RenderElement::<GlesRenderer>::draw(
                &self.inner,
                frame,
                src,
                dst,
                damage,
                opaque_regions,
                cache,
            )?;
            self.clean_up(frame)?;
        }
        Ok(())
    }

    fn underlying_storage(&self, _renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        // If scanout for things other than Wayland buffers is implemented, this will need to take
        // the target GPU into account.
        None
    }
}

impl<'render> RenderElement<TtyRenderer<'render>>
    for ClippedSurfaceRenderElement<TtyRenderer<'render>>
{
    fn draw(
        &self,
        frame: &mut TtyFrame<'render, '_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), TtyRendererError<'render>> {
        let split = self.in_front.split_damage(dst, damage);
        for (lit, damage) in parts(&split, damage) {
            self.set_up(frame.as_gles_frame(), lit)?;
            RenderElement::draw(&self.inner, frame, src, dst, damage, opaque_regions, cache)?;
            self.clean_up(frame.as_gles_frame())?;
        }
        Ok(())
    }

    fn underlying_storage(
        &self,
        _renderer: &mut TtyRenderer<'render>,
    ) -> Option<UnderlyingStorage<'_>> {
        // If scanout for things other than Wayland buffers is implemented, this will need to take
        // the target GPU into account.
        None
    }
}

impl RoundedCornerDamage {
    pub fn set_corner_radius(&mut self, corner_radius: CornerRadius) {
        if self.corner_radius == corner_radius {
            return;
        }

        // FIXME: make the damage granular.
        self.corner_radius = corner_radius;
        self.damage.damage_all();
    }

    pub fn set_oil_text(&mut self, oil_text: f32) {
        if self.oil_text != oil_text {
            self.oil_text = oil_text;
            self.damage.damage_all();
        }
    }

    pub fn render(&self, geometry: Rectangle<f64, Logical>) -> ExtraDamageElement {
        self.damage.render(geometry)
    }
}

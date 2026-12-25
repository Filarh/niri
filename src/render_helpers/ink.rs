//! Draws wet paint: blots are first summed up into a texture with the pigment and the thickness of
//! the paint, where they flow together, and `ink.frag` turns that into paint with a relief that
//! settles into the relief of the picture below.

use std::collections::HashMap;
use std::rc::Rc;

use anyhow::Context as _;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::{Element, Id, Kind, RenderElement};
use smithay::backend::renderer::gles::{
    ffi, link_program, GlesError, GlesFrame, GlesRenderer, GlesTexture, Uniform,
};
use smithay::backend::renderer::utils::{CommitCounter, DamageBag, DamageSet, DamageSnapshot};
use smithay::backend::renderer::{ContextId, Offscreen as _, Renderer as _};
use smithay::gpu_span_location;
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Scale, Size};

use super::canvas_relief::Relief;
use super::gl_pass::{draw_triangles, set_target};
use super::renderer::AsGlesFrame as _;
use super::shader_element::ShaderRenderElement;
use super::shaders::{ProgramType, Shaders};
use crate::backend::tty::{TtyFrame, TtyRenderer, TtyRendererError};

/// How much smaller than the canvas the texture is.
const DOWNSAMPLE: f64 = 2.;

/// Numbers per vertex of a blot.
const VERTEX: usize = 10;

/// A blot of paint to draw, in logical coordinates.
#[derive(Debug, Clone, Copy)]
pub struct Stamp {
    pub center: Point<f64, Logical>,
    /// Unit vector that it's stretched along.
    pub axis: Point<f64, Logical>,
    pub radius: f64,
    pub stretch: f64,
    /// How far it can reach out, relative to the radius.
    pub reach: f64,
    pub thickness: f32,
    /// Place in the colors of the [`Look`]: from low to high, and from calm to the deepest.
    pub pigment: [f32; 2],
    /// From 1 to 0 for dry.
    pub wetness: f32,
    pub seed: f32,
    /// How uneven the shape is, from 0 for round to 1.
    pub uneven: f32,
}

impl Stamp {
    /// Two triangles: position on the canvas, position in the blot, pigment and wetness, thickness,
    /// seed, unevenness.
    fn vertices(&self) -> [[f32; VERTEX]; 6] {
        let across = Point::<f64, Logical>::from((-self.axis.y, self.axis.x));
        [
            (-1., -1.),
            (1., -1.),
            (1., 1.),
            (-1., -1.),
            (1., 1.),
            (-1., 1.),
        ]
        .map(|(x, y)| {
            let (x, y) = (x * self.reach, y * self.reach);
            let pos = self.center
                + self.axis.upscale(x * self.radius * self.stretch)
                + across.upscale(y * self.radius);
            let [pitch, heat] = self.pigment;
            [
                pos.x as f32,
                pos.y as f32,
                x as f32,
                y as f32,
                pitch,
                heat,
                self.wetness,
                self.thickness,
                self.seed,
                self.uneven,
            ]
        })
    }
}

/// Program that sums up the blots.
#[derive(Debug, Clone)]
pub struct BlotProgram {
    program: ffi::types::GLuint,
    uniform_size: ffi::types::GLint,
    /// Position on the canvas, position in the blot, pigment and wetness, and thickness,
    /// seed and unevenness.
    attributes: [(ffi::types::GLint, i32); 4],
}

impl BlotProgram {
    pub fn compile(renderer: &mut GlesRenderer) -> Result<Self, GlesError> {
        renderer.with_context(|gl| unsafe {
            let program = link_program(
                gl,
                include_str!("shaders/ink_blot.vert"),
                concat!(
                    include_str!("shaders/ink_blot.frag"),
                    include_str!("shaders/noise.frag")
                ),
            )?;
            Ok(Self {
                program,
                uniform_size: gl.GetUniformLocation(program, c"size".as_ptr()),
                attributes: [
                    (gl.GetAttribLocation(program, c"pos".as_ptr()), 2),
                    (gl.GetAttribLocation(program, c"local".as_ptr()), 2),
                    (gl.GetAttribLocation(program, c"pigment".as_ptr()), 3),
                    (gl.GetAttribLocation(program, c"paint".as_ptr()), 3),
                ],
            })
        })?
    }
}

/// What of a canvas shows paint, and how it's drawn.
#[derive(Debug)]
struct Painted {
    /// Covers all of the canvas.
    shader: ShaderRenderElement,
    /// What gets damaged: few big rectangles.
    parts: Vec<Rectangle<f64, Logical>>,
    /// What gets drawn: closely around the paint, and without overlaps.
    strips: Vec<Rectangle<f64, Logical>>,
}

/// Shows the paint of one canvas.
///
/// It's always as big as the canvas and stays when there's no paint: an element that comes, goes
/// or resizes makes everything behind it repaint, and effects in front compute again. Only the
/// parts with paint are damaged and drawn.
#[derive(Debug, Clone)]
pub struct InkRenderElement {
    id: Id,
    size: Size<f64, Logical>,
    damage: DamageSnapshot<i32, Physical>,
    painted: Option<Rc<Painted>>,
}

/// The paint of one canvas.
#[derive(Debug)]
pub struct InkCanvas {
    id: Id,
    size: Size<f64, Logical>,
    look: Look,
    relief: Option<Relief>,
    parts: Vec<Rectangle<f64, Logical>>,
    strips: Vec<Rectangle<f64, Logical>>,
    vertices: Vec<[f32; VERTEX]>,
    /// Whether what's painted is behind the above.
    outdated: bool,
    texture: Option<(ContextId<GlesTexture>, GlesTexture)>,
    painted: Option<Rc<Painted>>,
    damage: DamageBag<i32, Physical>,
}

/// Properties of the paint that the shader shares with whoever computes it.
#[derive(Debug, Default, Clone, Copy)]
pub struct Look {
    /// Thickness below which the canvas shows.
    pub thin: f32,
    /// How far paint creeps along the grain of the canvas, in logical pixels.
    pub creep: f32,
    /// Low, high, peak and deep.
    pub colors: [[f32; 3]; 4],
}

impl Default for InkCanvas {
    fn default() -> Self {
        Self {
            id: Id::new(),
            size: Size::default(),
            look: Look::default(),
            relief: None,
            parts: Vec::new(),
            strips: Vec::new(),
            vertices: Vec::new(),
            outdated: false,
            texture: None,
            painted: None,
            damage: DamageBag::default(),
        }
    }
}

impl InkCanvas {
    pub fn damage_all(&mut self) {
        self.outdated = true;
    }

    /// Takes the next state of the paint. It shows only on `parts` of the canvas, and is drawn in
    /// `strips` of them, which must not overlap.
    pub fn update(
        &mut self,
        size: Size<f64, Logical>,
        look: Look,
        relief: Option<&Relief>,
        parts: impl Iterator<Item = Rectangle<f64, Logical>>,
        strips: impl Iterator<Item = Rectangle<f64, Logical>>,
        stamps: impl Iterator<Item = Stamp>,
    ) {
        if self.size != size {
            self.size = size;
            self.texture = None;
        }
        self.look = look;
        self.relief = relief.cloned();
        self.parts.clear();
        self.parts.extend(parts);
        self.strips.clear();
        self.strips.extend(strips);
        self.vertices.clear();
        self.vertices.extend(stamps.flat_map(|s| s.vertices()));
        self.outdated = true;
    }

    pub fn render(
        &mut self,
        renderer: &mut GlesRenderer,
        size: Size<f64, Logical>,
        scale: f64,
    ) -> InkRenderElement {
        let other_renderer = self
            .texture
            .as_ref()
            .is_some_and(|(context, _)| *context != renderer.context_id());
        if std::mem::take(&mut self.outdated) || other_renderer {
            let before = self.painted.take();
            self.painted = self.paint(renderer, scale).unwrap_or_else(|err| {
                warn!("error painting ink: {err:?}");
                None
            });
            let changed = [&before, &self.painted]
                .into_iter()
                .flatten()
                .flat_map(|painted| &painted.parts)
                .map(|part| part.to_physical_precise_up(scale));
            self.damage.add(changed);
        }

        InkRenderElement {
            id: self.id.clone(),
            size,
            damage: self.damage.snapshot(),
            painted: self.painted.clone(),
        }
    }

    fn paint(
        &mut self,
        renderer: &mut GlesRenderer,
        scale: f64,
    ) -> anyhow::Result<Option<Rc<Painted>>> {
        let _span = tracy_client::span!("InkCanvas::paint");

        if self.parts.is_empty() {
            // Dry paint keeps no video memory.
            self.texture = None;
            self.relief = None;
            return Ok(None);
        }
        let Some(program) = Shaders::get(renderer).ink_blot.clone() else {
            return Ok(None);
        };
        let context = renderer.context_id();
        let texture = match self.texture.take() {
            Some((of, texture)) if of == context => texture,
            _ => create_texture(renderer, self.size)?,
        };
        sum_up(renderer, &program, &texture, self.size, &self.vertices)
            .context("error summing up blots")?;

        let canvas_size = [self.size.w as f32, self.size.h as f32];
        let [low, high, peak, deep] = self.look.colors;
        // Without a relief any texture does, since it isn't looked at.
        let relief = self.relief.as_ref();
        let relief_texture = relief.map_or(&texture, |relief| &relief.texture).clone();
        let flag = |on: bool| if on { 1f32 } else { 0. };
        let shader = ShaderRenderElement::new(
            ProgramType::Ink,
            self.size,
            None,
            scale as f32,
            1.,
            Rc::new([
                Uniform::new("canvas_size", canvas_size),
                Uniform::new("texel", canvas_size.map(|size| DOWNSAMPLE as f32 / size)),
                Uniform::new("thin", self.look.thin),
                Uniform::new("creep", self.look.creep),
                Uniform::new("low", low),
                Uniform::new("high", high),
                Uniform::new("peak", peak),
                Uniform::new("deep", deep),
                Uniform::new("relief_on", flag(relief.is_some())),
                Uniform::new("relief_flip", flag(relief.is_some_and(|r| r.flipped))),
            ]),
            HashMap::from([
                (String::from("ink"), texture.clone()),
                (String::from("relief"), relief_texture),
            ]),
            Kind::Unspecified,
        );
        self.texture = Some((context, texture));
        Ok(Some(Rc::new(Painted {
            shader,
            parts: self.parts.clone(),
            strips: self.strips.clone(),
        })))
    }
}

impl Painted {
    /// The part of `damage` that shows paint, on a canvas drawn at `size`.
    fn damaged(
        &self,
        canvas: Size<f64, Logical>,
        size: Size<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
    ) -> Vec<Rectangle<i32, Physical>> {
        let scale = Scale::from((f64::from(size.w) / canvas.w, f64::from(size.h) / canvas.h));
        // Rounds the corners rather than the size, so that neighbors don't overlap.
        let corner = |pos: Point<f64, Logical>| pos.to_physical(scale).to_i32_round();
        self.strips
            .iter()
            .map(|part| Rectangle::from_extremities(corner(part.loc), corner(part.loc + part.size)))
            .flat_map(|part| {
                damage
                    .iter()
                    .filter_map(move |rect| rect.intersection(part))
            })
            .collect()
    }
}

impl Element for InkRenderElement {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.damage.current_commit()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        Rectangle::from_size(Size::from((1., 1.)))
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        Rectangle::from_size(self.size).to_physical_precise_round(scale)
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.damage
            .damage_since(commit)
            .unwrap_or_else(|| DamageSet::from_slice(&[self.geometry(scale)]))
    }
}

impl RenderElement<GlesRenderer> for InkRenderElement {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let Some(painted) = &self.painted else {
            return Ok(());
        };
        let damage = painted.damaged(self.size, dst.size, damage);
        if damage.is_empty() {
            return Ok(());
        }
        let shader = &painted.shader;
        RenderElement::<GlesRenderer>::draw(shader, frame, src, dst, &damage, opaque_regions, cache)
    }
}

impl<'render> RenderElement<TtyRenderer<'render>> for InkRenderElement {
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
}

fn create_texture(
    renderer: &mut GlesRenderer,
    size: Size<f64, Logical>,
) -> anyhow::Result<GlesTexture> {
    let size: Size<i32, Buffer> = Size::from((
        (size.w / DOWNSAMPLE).ceil().max(1.) as i32,
        (size.h / DOWNSAMPLE).ceil().max(1.) as i32,
    ));
    // Half floats keep the relief of thin paint smooth. Not all hardware can draw to them.
    renderer
        .create_buffer(Fourcc::Abgr16161616f, size)
        .or_else(|_| renderer.create_buffer(Fourcc::Abgr8888, size))
        .context("error creating ink texture")
}

fn sum_up(
    renderer: &mut GlesRenderer,
    program: &BlotProgram,
    texture: &GlesTexture,
    canvas: Size<f64, Logical>,
    vertices: &[[f32; VERTEX]],
) -> Result<(), GlesError> {
    use smithay::backend::renderer::Texture as _;

    renderer.with_profiled_context(gpu_span_location!("ink blots"), |gl| unsafe {
        let mut fbo = 0;
        gl.GenFramebuffers(1, &mut fbo);
        gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, fbo);
        set_target(gl, texture.tex_id(), texture.size());

        gl.Disable(ffi::SCISSOR_TEST);
        gl.ClearColor(0., 0., 0., 0.);
        gl.Clear(ffi::COLOR_BUFFER_BIT);
        gl.Enable(ffi::BLEND);
        gl.BlendEquation(ffi::FUNC_ADD);
        gl.BlendFunc(ffi::ONE, ffi::ONE);

        gl.UseProgram(program.program);
        gl.Uniform2f(program.uniform_size, canvas.w as f32, canvas.h as f32);
        draw_triangles(gl, &program.attributes, vertices);

        gl.Disable(ffi::BLEND);
        gl.BlendFunc(ffi::ONE, ffi::ONE_MINUS_SRC_ALPHA);
        gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, 0);
        gl.DeleteFramebuffers(1, &fbo);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighboring_parts_are_drawn_once() {
        let rect = |x: f64, w: f64| Rectangle::new(Point::from((x, 0.)), Size::from((w, 10.)));
        let painted = Painted {
            shader: ShaderRenderElement::empty(ProgramType::Ink, Kind::Unspecified),
            parts: Vec::new(),
            strips: vec![rect(0., 3.3), rect(3.3, 4.4)],
        };
        let canvas = Size::from((20., 10.));
        let size = Size::from((30, 15));
        let all = [Rectangle::from_size(size)];
        let drawn = painted.damaged(canvas, size, &all);
        assert_eq!(drawn.len(), 2);
        assert!(!drawn[0].overlaps(drawn[1]));
        assert_eq!(drawn[0].loc.x + drawn[0].size.w, drawn[1].loc.x);
    }

    #[test]
    fn the_element_stays_the_same_without_paint() {
        let element = |canvas: &InkCanvas| InkRenderElement {
            id: canvas.id.clone(),
            size: Size::from((100., 50.)),
            damage: canvas.damage.snapshot(),
            painted: None,
        };
        let mut canvas = InkCanvas::default();
        let before = element(&canvas);
        let part = Rectangle::new(Point::from((10, 10)), Size::from((5, 5)));
        canvas.damage.add([part]);
        let after = element(&canvas);
        let scale = Scale::from(1.);
        assert_eq!(before.id(), after.id());
        assert_eq!(before.geometry(scale), after.geometry(scale));
        let damage = after.damage_since(scale, Some(before.current_commit()));
        assert_eq!(damage.to_vec(), [part]);
    }

    #[test]
    fn a_stamp_reaches_as_far_as_it_says() {
        let stamp = Stamp {
            center: Point::from((100., 100.)),
            axis: Point::from((0., 1.)),
            radius: 10.,
            stretch: 2.,
            reach: 1.5,
            thickness: 1.,
            pigment: [1.; 2],
            wetness: 1.,
            seed: 0.,
            uneven: 1.,
        };
        let max = |i: usize| {
            let values = stamp.vertices().map(|v| v[i]);
            values.into_iter().fold(f32::MIN, f32::max)
        };
        assert_eq!((max(0), max(1)), (115., 130.));
        assert_eq!((max(2), max(3)), (1.5, 1.5));
    }
}

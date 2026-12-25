//! Draws wet paint: blots are first summed up into a texture with the color and the thickness of the
//! paint, where they flow together, and `ink.frag` turns that into paint with a relief.

use std::collections::HashMap;
use std::iter::zip;
use std::rc::Rc;

use anyhow::Context as _;
use glam::{Mat3, Vec2};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::gles::{
    ffi, link_program, GlesError, GlesRenderer, GlesTexture, Uniform,
};
use smithay::backend::renderer::{ContextId, Offscreen as _, Renderer as _};
use smithay::gpu_span_location;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Size};

use super::gl_pass::{draw_triangles, set_target};
use super::shader_element::ShaderRenderElement;
use super::shaders::{mat3_uniform, ProgramType, Shaders};

pub type InkRenderElement = ShaderRenderElement;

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
    pub color: [f32; 3],
    pub seed: f32,
    /// How uneven the shape is, from 0 for round to 1.
    pub uneven: f32,
}

impl Stamp {
    /// Two triangles: position on the canvas, position in the blot, color, thickness, seed,
    /// unevenness.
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
            let [r, g, b] = self.color;
            [
                pos.x as f32,
                pos.y as f32,
                x as f32,
                y as f32,
                r,
                g,
                b,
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
    /// Position on the canvas, position in the blot, color, and thickness, seed and unevenness.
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
                    (gl.GetAttribLocation(program, c"color".as_ptr()), 3),
                    (gl.GetAttribLocation(program, c"paint".as_ptr()), 3),
                ],
            })
        })?
    }
}

/// The paint of one canvas, and the elements that show it.
#[derive(Debug, Default)]
pub struct InkCanvas {
    size: Size<f64, Logical>,
    thin: f32,
    parts: Vec<Rectangle<f64, Logical>>,
    vertices: Vec<[f32; VERTEX]>,
    /// Whether the texture and the elements are behind the above.
    outdated: bool,
    texture: Option<(ContextId<GlesTexture>, GlesTexture)>,
    elements: Vec<ShaderRenderElement>,
}

impl InkCanvas {
    pub fn damage_all(&mut self) {
        self.outdated = true;
    }

    /// Takes the next state of the paint. It shows only on `parts` of the canvas, and only where
    /// it's thicker than `thin`.
    pub fn update(
        &mut self,
        size: Size<f64, Logical>,
        thin: f32,
        parts: impl Iterator<Item = Rectangle<f64, Logical>>,
        stamps: impl Iterator<Item = Stamp>,
    ) {
        if self.size != size {
            self.size = size;
            self.texture = None;
        }
        self.thin = thin;
        self.parts.clear();
        self.parts.extend(parts);
        self.vertices.clear();
        self.vertices.extend(stamps.flat_map(|s| s.vertices()));
        self.outdated = true;
    }

    pub fn render(
        &mut self,
        renderer: &mut GlesRenderer,
        scale: f64,
        push: &mut dyn FnMut(InkRenderElement),
    ) {
        let outdated = std::mem::take(&mut self.outdated);
        let other_renderer = self
            .texture
            .as_ref()
            .is_none_or(|(context, _)| *context != renderer.context_id());
        if outdated || other_renderer {
            if let Err(err) = self.paint(renderer, scale) {
                warn!("error painting ink: {err:?}");
                self.elements.clear();
            }
        }
        for element in &self.elements {
            push(element.clone());
        }
    }

    fn paint(&mut self, renderer: &mut GlesRenderer, scale: f64) -> anyhow::Result<()> {
        let _span = tracy_client::span!("InkCanvas::paint");

        let Some(program) = Shaders::get(renderer).ink_blot.clone() else {
            return Ok(());
        };
        let context = renderer.context_id();
        let texture = match self.texture.take() {
            Some((of, texture)) if of == context => texture,
            _ => create_texture(renderer, self.size)?,
        };
        sum_up(renderer, &program, &texture, self.size, &self.vertices)
            .context("error summing up blots")?;

        let new = || ShaderRenderElement::empty(ProgramType::Ink, Kind::Unspecified);
        self.elements.resize_with(self.parts.len(), new);
        for (element, part) in zip(&mut self.elements, &self.parts) {
            let part: Rectangle<i32, Physical> = part.to_physical_precise_up(scale);
            let part = part.to_f64().to_logical(scale);
            let loc = Vec2::new(part.loc.x as f32, part.loc.y as f32);
            let size = Vec2::new(part.size.w as f32, part.size.h as f32);
            let input_to_canvas = Mat3::from_translation(loc) * Mat3::from_scale(size);
            element.update(
                part.size,
                None,
                scale as f32,
                1.,
                Rc::new([
                    mat3_uniform("input_to_canvas", input_to_canvas),
                    Uniform::new("canvas_size", [self.size.w as f32, self.size.h as f32]),
                    Uniform::new("thin", self.thin),
                ]),
                HashMap::from([(String::from("ink"), texture.clone())]),
            );
            *element = element.clone().with_location(part.loc);
        }
        self.texture = Some((context, texture));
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
    fn a_stamp_reaches_as_far_as_it_says() {
        let stamp = Stamp {
            center: Point::from((100., 100.)),
            axis: Point::from((0., 1.)),
            radius: 10.,
            stretch: 2.,
            reach: 1.5,
            thickness: 1.,
            color: [1.; 3],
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

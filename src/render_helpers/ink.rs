//! Draws wet paint: the pigment and the thickness of its cells are first smoothed out into a bigger
//! texture, and `ink.frag` turns that into paint with a relief that settles into the relief of the
//! picture below.

use std::collections::HashMap;
use std::rc::Rc;

use anyhow::{ensure, Context as _};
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
use super::gl_pass::{bind_texture, draw_triangles, set_target, with_framebuffer};
use super::renderer::AsGlesFrame as _;
use super::shader_element::ShaderRenderElement;
use super::shaders::{ProgramType, Shaders};
use crate::backend::tty::{TtyFrame, TtyRenderer, TtyRendererError};

/// How much smaller than the canvas the texture is.
const DOWNSAMPLE: f64 = 2.;

/// Wet paint, as cells of a grid on the canvas.
#[derive(Debug, Default)]
pub struct Paint {
    /// Where paint can show, few big rectangles.
    pub parts: Vec<Rectangle<f64, Logical>>,
    /// The same, closely around the paint; these don't overlap.
    pub strips: Vec<Rectangle<f64, Logical>>,
    /// Everywhere that there's paint, also where it doesn't show.
    pub areas: Vec<Rectangle<f64, Logical>>,
    /// Number of cells.
    pub grid: Size<i32, Buffer>,
    /// Size of a cell, in logical pixels.
    pub cell: f64,
    /// Place in the colors of the [`Look`], from low to high and from calm to the deepest,
    /// and how wet it is, all times the thickness; and the thickness. Row by row.
    pub texels: Vec<[f32; 4]>,
}

/// Program that smooths out the cells.
#[derive(Debug, Clone)]
pub struct SmoothProgram {
    program: ffi::types::GLuint,
    uniform_size: ffi::types::GLint,
    uniform_grid: ffi::types::GLint,
    uniform_cell: ffi::types::GLint,
    uniform_cells: ffi::types::GLint,
    attrib_pos: ffi::types::GLint,
}

impl SmoothProgram {
    pub fn compile(renderer: &mut GlesRenderer) -> Result<Self, GlesError> {
        renderer.with_context(|gl| unsafe {
            let program = link_program(
                gl,
                include_str!("shaders/ink_smooth.vert"),
                include_str!("shaders/ink_smooth.frag"),
            )?;
            let uniform = |name: &std::ffi::CStr| gl.GetUniformLocation(program, name.as_ptr());
            Ok(Self {
                program,
                uniform_size: uniform(c"size"),
                uniform_grid: uniform(c"grid"),
                uniform_cell: uniform(c"cell"),
                uniform_cells: uniform(c"cells"),
                attrib_pos: gl.GetAttribLocation(program, c"pos".as_ptr()),
            })
        })?
    }
}

/// Textures of one renderer.
#[derive(Debug, Clone)]
struct Textures {
    of: ContextId<GlesTexture>,
    cells: GlesTexture,
    smooth: GlesTexture,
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
    paint: Paint,
    /// Whether what's painted is behind the above.
    outdated: bool,
    textures: Option<Textures>,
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
            paint: Paint::default(),
            outdated: false,
            textures: None,
            painted: None,
            damage: DamageBag::default(),
        }
    }
}

impl InkCanvas {
    pub fn damage_all(&mut self) {
        self.outdated = true;
    }

    /// Takes the next state of the paint.
    pub fn update(
        &mut self,
        size: Size<f64, Logical>,
        look: Look,
        relief: Option<&Relief>,
        paint: Paint,
    ) {
        if self.size != size {
            self.size = size;
            self.textures = None;
        }
        self.look = look;
        self.relief = relief.cloned();
        self.paint = paint;
        self.outdated = true;
    }

    pub fn render(
        &mut self,
        renderer: &mut GlesRenderer,
        size: Size<f64, Logical>,
        scale: f64,
    ) -> InkRenderElement {
        let other_renderer = self
            .textures
            .as_ref()
            .is_some_and(|textures| textures.of != renderer.context_id());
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

        if self.paint.parts.is_empty() {
            // Dry paint keeps no video memory.
            self.textures = None;
            self.relief = None;
            return Ok(None);
        }
        let Some(program) = Shaders::get(renderer).ink_smooth.clone() else {
            return Ok(None);
        };
        let context = renderer.context_id();
        let textures = match self.textures.take() {
            Some(textures) if textures.of == context => textures,
            _ => Textures::create(renderer, self.size, self.paint.grid)?,
        };
        smooth_out(renderer, &program, &textures, self.size, &self.paint)
            .context("error smoothing out the paint")?;

        let texture = &textures.smooth;
        let canvas_size = [self.size.w as f32, self.size.h as f32];
        let [low, high, peak, deep] = self.look.colors;
        // Without a relief any texture does, since it isn't looked at.
        let relief = self.relief.as_ref();
        let relief_texture = relief.map_or(texture, |relief| &relief.texture).clone();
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
        self.textures = Some(textures);
        Ok(Some(Rc::new(Painted {
            shader,
            parts: self.paint.parts.clone(),
            strips: self.paint.strips.clone(),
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

impl Textures {
    fn create(
        renderer: &mut GlesRenderer,
        canvas: Size<f64, Logical>,
        grid: Size<i32, Buffer>,
    ) -> anyhow::Result<Self> {
        let smooth = Size::from((
            (canvas.w / DOWNSAMPLE).ceil().max(1.) as i32,
            (canvas.h / DOWNSAMPLE).ceil().max(1.) as i32,
        ));
        // Half floats keep the relief of thin paint smooth.
        let mut create = |size| {
            renderer
                .create_buffer(Fourcc::Abgr16161616f, size)
                .context("error creating ink texture")
        };
        let (cells, smooth) = (create(grid)?, create(smooth)?);
        let of = renderer.context_id();
        Ok(Self { of, cells, smooth })
    }
}

fn smooth_out(
    renderer: &mut GlesRenderer,
    program: &SmoothProgram,
    textures: &Textures,
    canvas: Size<f64, Logical>,
    paint: &Paint,
) -> anyhow::Result<()> {
    use smithay::backend::renderer::Texture as _;

    let grid = paint.grid;
    ensure!(textures.cells.size() == grid && paint.texels.len() == (grid.w * grid.h) as usize);
    let vertices: Vec<[f32; 2]> = paint
        .areas
        .iter()
        .flat_map(|area| {
            let (from, to) = (area.loc, area.loc + area.size);
            let [a, b, c, d] = [
                (from.x, from.y),
                (to.x, from.y),
                (from.x, to.y),
                (to.x, to.y),
            ]
            .map(|(x, y)| [x as f32, y as f32]);
            [a, b, c, c, b, d]
        })
        .collect();

    renderer.with_profiled_context(gpu_span_location!("ink cells"), |gl| unsafe {
        bind_texture(gl, 0, &textures.cells);
        gl.PixelStorei(ffi::UNPACK_ROW_LENGTH, 0);
        gl.TexSubImage2D(
            ffi::TEXTURE_2D,
            0,
            0,
            0,
            grid.w,
            grid.h,
            ffi::RGBA,
            ffi::FLOAT,
            paint.texels.as_ptr().cast(),
        );
        with_framebuffer(gl, || {
            set_target(gl, textures.smooth.tex_id(), textures.smooth.size());
            gl.ClearColor(0., 0., 0., 0.);
            gl.Clear(ffi::COLOR_BUFFER_BIT);

            gl.UseProgram(program.program);
            gl.Uniform2f(program.uniform_size, canvas.w as f32, canvas.h as f32);
            gl.Uniform2f(program.uniform_grid, grid.w as f32, grid.h as f32);
            gl.Uniform1f(program.uniform_cell, paint.cell as f32);
            gl.Uniform1i(program.uniform_cells, 0);
            draw_triangles(gl, &[(program.attrib_pos, 2)], &vertices);
        });
        gl.BindTexture(ffi::TEXTURE_2D, 0);
    })?;
    Ok(())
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
}

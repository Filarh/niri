//! The patch of oil paint around what a surface shows, sketched with a few quick strokes.
//!
//! A painting that ends exactly where a surface does looks like a box, so the strokes reach past
//! it, each by a different length, and join what's close together, like the rows of a menu. Where
//! they go is up to a seed that's drawn whenever the surface appears.
//!
//! The patch only changes with the contents of the surface, and is computed at a quarter of the
//! resolution, so it costs next to nothing.

use std::rc::Rc;

use anyhow::Context as _;
use glam::{Mat3, Vec2};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::gles::{ffi, link_program, GlesError, GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::CommitCounter;
use smithay::backend::renderer::{ContextId, Offscreen as _, Renderer as _, Texture as _};
use smithay::gpu_span_location;
use smithay::utils::{Buffer, Logical, Physical, Point, Rectangle, Size};

use super::background_effect::EffectMask;
use super::gl_pass::{bind_texture, draw_quad, set_target, with_framebuffer};
use super::shaders::Shaders;

/// Logical pixels per pixel of the patch.
const PIXEL: f64 = 4.;

/// How a patch is sketched.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Look {
    /// How far paint usually goes past the contents, in logical pixels.
    pub spread: f64,
    /// Picks the strokes.
    pub seed: f32,
    /// What paint stays off, relative to the surface, e.g. the bar that a pop-up belongs to.
    pub keep_out: Option<Rectangle<f64, Logical>>,
}

impl Look {
    /// The farthest that paint can get past the contents.
    fn reach(&self) -> f64 {
        self.spread * 3.
    }

    /// Width of a stroke.
    fn width(&self) -> f64 {
        self.spread * 1.2
    }

    /// How far from the middle of a stroke it can still be seen.
    fn half_width(&self) -> f64 {
        self.width() * 0.8
    }

    /// How far contents have at least some paint around them.
    fn cover(&self) -> f64 {
        self.spread * 1.6
    }

    /// Space that the patch needs around the surface, in whole physical pixels.
    pub fn margin(&self, scale: f64) -> f64 {
        (self.reach() * scale).ceil() / scale
    }

    /// The area that paint can get to when the surface covers `geometry`.
    pub fn around(&self, geometry: Rectangle<f64, Logical>, scale: f64) -> Rectangle<f64, Logical> {
        let margin = self.margin(scale);
        Rectangle::new(
            geometry.loc - Point::from((margin, margin)),
            geometry.size + Size::from((margin, margin)).upscale(2.),
        )
    }
}

/// A seed for the next surface that appears.
pub fn draw_seed() -> f32 {
    fastrand::f32() * 61.
}

/// Everything that a patch depends on.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    context: ContextId<GlesTexture>,
    look: Look,
    /// Size of the area that the contents are in.
    size: Size<f64, Logical>,
    /// Position of that area relative to the surface.
    origin: Point<f64, Logical>,
    scale: f64,
    geo_to_mask: Mat3,
    threshold: f32,
}

#[derive(Debug)]
struct Patch {
    key: Key,
    commit: Option<CommitCounter>,
    /// The patch, and another texture for the steps in between.
    texture: GlesTexture,
    spare: GlesTexture,
}

/// Keeps the patch of one surface.
#[derive(Debug, Default)]
pub struct Sketch {
    patch: Option<Patch>,
}

/// What of a surface to sketch around.
#[derive(Debug)]
pub struct Contents<'a> {
    /// Where the surface shows anything.
    pub mask: &'a EffectMask,
    /// The area that `mask` is for, relative to the surface.
    pub geometry: Rectangle<f64, Logical>,
    pub scale: f64,
    /// Changes along with the contents.
    pub commit: Option<CommitCounter>,
}

impl Sketch {
    /// The commit that the patch shows.
    pub fn commit(&self) -> Option<CommitCounter> {
        self.patch.as_ref().and_then(|patch| patch.commit)
    }

    /// Sketches again if anything changed. Returns the mask for the area [`Look::around()`] the
    /// geometry of the contents, and what changed.
    pub fn update(
        &mut self,
        renderer: &mut GlesRenderer,
        contents: &Contents<'_>,
        look: Look,
    ) -> anyhow::Result<(EffectMask, Changed)> {
        let key = Key {
            context: renderer.context_id(),
            look,
            size: contents.geometry.size,
            origin: contents.geometry.loc,
            scale: contents.scale,
            geo_to_mask: contents.mask.geo_to_mask,
            threshold: contents.mask.threshold,
        };

        let changed = match &self.patch {
            Some(patch) if patch.key != key => Changed::All,
            Some(patch) if patch.commit != contents.commit => Changed::Contents,
            Some(_) => Changed::Nothing,
            None => Changed::All,
        };
        if changed != Changed::Nothing {
            let area = look.around(contents.geometry, contents.scale);
            let patch = self.sketch(renderer, contents, area, key)?;
            self.patch = Some(patch);
        }

        let patch = self.patch.as_ref().context("there must be a patch")?;
        let mask = EffectMask {
            texture: patch.texture.clone(),
            geo_to_mask: Mat3::IDENTITY,
            // Where paint is thinner than that, it's dabs of the picture itself; see `ground.frag`.
            threshold: 0.3,
            softness: 0.6,
            sketched: true,
        };
        Ok((mask, changed))
    }

    fn sketch(
        &mut self,
        renderer: &mut GlesRenderer,
        contents: &Contents<'_>,
        area: Rectangle<f64, Logical>,
        key: Key,
    ) -> anyhow::Result<Patch> {
        let _span = tracy_client::span!("Sketch::sketch");

        let program = Shaders::get(renderer)
            .sketch
            .clone()
            .context("there's no sketch program")?;

        let size = texture_size(area.size);
        let before = self.patch.take();
        let (texture, spare) = match before {
            Some(patch) if patch.key.context == key.context && patch.texture.size() == size => {
                (patch.texture, patch.spare)
            }
            _ => {
                let mut create = || {
                    renderer
                        .create_buffer(Fourcc::Abgr8888, size)
                        .context("error creating sketch texture")
                };
                (create()?, create()?)
            }
        };

        program
            .run(renderer, contents, area, key.look, &texture, &spare)
            .context("error sketching")?;
        Ok(Patch {
            key,
            commit: contents.commit,
            texture,
            spare,
        })
    }
}

/// What of a patch changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    Nothing,
    /// Only what's around the parts of the surface that changed.
    Contents,
    All,
}

/// The part of the patch that depends on `damage` to the contents, relative to the patch.
///
/// Both `damage` and `geometry` are relative to the surface.
pub fn damaged(
    look: Look,
    geometry: Rectangle<f64, Logical>,
    damage: Rectangle<f64, Logical>,
    scale: f64,
) -> Rectangle<i32, Physical> {
    let area = look.around(geometry, scale);
    let mut part = look.around(damage, scale);
    part.loc -= area.loc;
    // Strokes look for contents up and down from their middle.
    part.loc.y -= look.half_width();
    part.size.h += look.half_width() * 2.;
    // Patch pixels are blended between.
    part.loc -= Point::from((PIXEL, PIXEL));
    part.size += Size::from((PIXEL, PIXEL)).upscale(2.);
    part.to_physical_precise_up(scale)
}

fn texture_size(size: Size<f64, Logical>) -> Size<i32, Buffer> {
    let pixels = |len: f64| (len / PIXEL).ceil().max(1.) as i32;
    Size::new(pixels(size.w), pixels(size.h))
}

#[derive(Debug, Clone)]
pub struct SketchProgram(Rc<[Step; 4]>);

#[derive(Debug)]
struct Step {
    program: ffi::types::GLuint,
    attrib_vert: ffi::types::GLint,
}

impl SketchProgram {
    pub fn compile(renderer: &mut GlesRenderer) -> anyhow::Result<Self> {
        renderer
            .with_context(|gl| unsafe {
                Ok(Self(Rc::new([
                    Step::compile(gl, "STEP_CONTENT")?,
                    Step::compile(gl, "STEP_DOWN")?,
                    Step::compile(gl, "STEP_ACROSS")?,
                    Step::compile(gl, "STEP_STROKES")?,
                ])))
            })
            .context("error making GL context current")?
    }

    fn run(
        &self,
        renderer: &mut GlesRenderer,
        contents: &Contents<'_>,
        area: Rectangle<f64, Logical>,
        look: Look,
        texture: &GlesTexture,
        spare: &GlesTexture,
    ) -> Result<(), GlesError> {
        let vec = |p: Point<f64, Logical>| Vec2::new(p.x as f32, p.y as f32);
        let size = vec(area.size.to_point());
        let geo_size = vec(contents.geometry.size.to_point());
        let offset = vec(area.loc - contents.geometry.loc);
        let patch_to_geo = Mat3::from_scale(1. / geo_size)
            * Mat3::from_translation(offset)
            * Mat3::from_scale(size);
        // Far away if there's nothing to stay off.
        let nowhere = Rectangle::new(Point::from((-1e5, -1e5)), Size::default());
        let keep_out = look.keep_out.unwrap_or(nowhere);
        let keep_out_end = keep_out.loc + keep_out.size;

        let sources = [&contents.mask.texture, spare, texture, spare];
        let targets = [spare, texture, spare, texture];

        renderer.with_profiled_context(gpu_span_location!("sketch"), |gl| unsafe {
            with_framebuffer(gl, || {
                for ((step, source), target) in self.0.iter().zip(sources).zip(targets) {
                    gl.UseProgram(step.program);
                    let uniform = |name: &std::ffi::CStr| {
                        // Steps don't use all of them; missing ones are ignored.
                        gl.GetUniformLocation(step.program, name.as_ptr())
                    };
                    gl.Uniform1i(uniform(c"tex"), 0);
                    gl.Uniform2f(uniform(c"size"), size.x, size.y);
                    gl.Uniform1f(uniform(c"step_size"), PIXEL as f32);
                    gl.Uniform1f(uniform(c"seed"), look.seed);
                    gl.Uniform1f(uniform(c"reach"), look.reach() as f32);
                    gl.Uniform1f(uniform(c"width"), look.width() as f32);
                    gl.Uniform1f(uniform(c"cover"), look.cover() as f32);
                    gl.Uniform1f(uniform(c"mask_threshold"), contents.mask.threshold);
                    gl.Uniform1f(uniform(c"mask_softness"), contents.mask.softness);
                    gl.Uniform2f(uniform(c"origin"), area.loc.x as f32, area.loc.y as f32);
                    gl.Uniform4f(
                        uniform(c"keep_out"),
                        keep_out.loc.x as f32,
                        keep_out.loc.y as f32,
                        keep_out_end.x as f32,
                        keep_out_end.y as f32,
                    );
                    for (name, mat) in [
                        (c"patch_to_geo", patch_to_geo),
                        (c"geo_to_mask", contents.mask.geo_to_mask),
                    ] {
                        let mat = mat.to_cols_array();
                        gl.UniformMatrix3fv(uniform(name), 1, ffi::FALSE, mat.as_ptr());
                    }

                    bind_texture(gl, 0, source);
                    set_target(gl, target.tex_id(), target.size());
                    draw_quad(gl, step.attrib_vert);
                }

                gl.BindTexture(ffi::TEXTURE_2D, 0);
            })
        })
    }
}

impl Step {
    unsafe fn compile(gl: &ffi::Gles2, name: &str) -> anyhow::Result<Self> {
        let src = [
            &include_str!("shaders/sketch.frag").replace("//_DEFINES_", &format!("#define {name}")),
            include_str!("shaders/noise.frag"),
        ]
        .concat();
        let program = link_program(gl, include_str!("shaders/blur.vert"), &src)
            .with_context(|| format!("error compiling {name}"))?;
        Ok(Self {
            program,
            attrib_vert: gl.GetAttribLocation(program, c"vert".as_ptr()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Look = Look {
        spread: 13.,
        seed: 1.,
        keep_out: None,
    };

    #[test]
    fn the_area_stays_on_whole_pixels() {
        let geometry = Rectangle::new(Point::from((10., 20.)), Size::from((100., 50.)));
        for scale in [1., 1.25, 1.5, 2.] {
            let area = LOOK.around(geometry, scale);
            let moved = (geometry.loc.x - area.loc.x) * scale;
            assert!((moved - moved.round()).abs() < 1e-9);
            assert!(area.loc.x <= geometry.loc.x - LOOK.reach());
            let after = area.loc.x + area.size.w - 110.;
            assert!((after - (geometry.loc.x - area.loc.x)).abs() < 1e-9);
        }
    }

    #[test]
    fn strokes_fit_into_the_area() {
        // The farthest that the longest stroke gets up or down, as in the shader: the farther its
        // middle is from the contents, the narrower it is.
        let width = LOOK.width();
        for i in 0..=100 {
            let away = f64::from(i) / 100.;
            let along = f64::max(away - 0.15, 0.) / 0.85;
            let half = LOOK.half_width() * (1. - along * along).powf(0.25);
            assert!(away * width + half <= LOOK.reach());
        }
        assert!(LOOK.cover() <= LOOK.reach());
    }

    #[test]
    fn a_small_change_damages_only_what_is_around_it() {
        let geometry = Rectangle::from_size(Size::from((400., 700.)));
        let damage = Rectangle::new(Point::from((100., 100.)), Size::from((20., 20.)));
        let part = damaged(LOOK, geometry, damage, 1.);
        // The patch starts a margin before the surface, and so does the damage before the change.
        // Up and down there's half a stroke more.
        assert_eq!(part.loc, Point::from((96, 83)));
        assert_eq!(part.size, Size::from((106, 132)));
    }

    #[test]
    fn textures_are_never_empty() {
        assert_eq!(texture_size(Size::from((0., 9.))), Size::from((1, 3)));
    }
}

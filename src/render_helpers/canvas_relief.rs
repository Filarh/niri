//! The relief of the picture on the canvas, for paint that runs along its strokes.

use std::rc::Rc;
use std::time::Duration;

use anyhow::{ensure, Context as _};
use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::allocator::{Buffer as _, Fourcc};
use smithay::backend::renderer::gles::{ffi, GlesError, GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::{import_surface, RendererSurfaceStateUserData};
use smithay::backend::renderer::{Bind, Offscreen as _, Renderer as _, Texture as _};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Buffer, Size, Transform};
use smithay::wayland::compositor::with_states;
use smithay::wayland::dmabuf::get_dmabuf;

use super::gl_pass::{set_target, with_framebuffer};
use super::oil::{run_pass, PassProgram};
use super::pace::Pace;
use super::shaders::Shaders;
use crate::utils::grooves::Grooves;

/// Size of the grid that the strokes are looked for in.
const GRID: (i32, i32) = (128, 72);

/// How often to look for the strokes at most, while the picture keeps changing.
const MAX_FPS: u8 = 2;

/// The picture as something with a relief.
#[derive(Debug, Clone)]
pub struct Relief {
    pub texture: GlesTexture,
    pub flipped: bool,
    pub grooves: Rc<Grooves>,
}

/// Finds the relief of the picture on one output, and keeps its strokes.
#[derive(Debug, Default)]
pub struct CanvasRelief {
    grooves: Option<Rc<Grooves>>,
    /// Surface and its number of commits that the strokes were found for.
    found_for: Option<(WlSurface, u64)>,
    pace: Pace,
}

/// Averages the heights of a picture.
#[derive(Debug)]
pub struct HeightsProgram(PassProgram);

impl HeightsProgram {
    pub fn compile(renderer: &mut GlesRenderer) -> Result<Self, GlesError> {
        renderer.with_context(|gl| unsafe {
            let src = concat!(
                include_str!("shaders/heights.frag"),
                include_str!("shaders/noise.frag")
            );
            PassProgram::compile(gl, src).map(Self)
        })?
    }
}

impl CanvasRelief {
    /// Takes the picture from the surface that covers the canvas, the `commits`th of it.
    pub fn find(
        &mut self,
        renderer: &mut GlesRenderer,
        surface: &WlSurface,
        commits: u64,
        now: Duration,
    ) -> Option<Relief> {
        let (texture, flipped) = picture(renderer, surface)?;

        let same_picture = self
            .found_for
            .as_ref()
            .is_some_and(|(of, at)| of == surface && *at == commits);
        let grooves = match &self.grooves {
            Some(grooves) if same_picture || self.pace.step(now, MAX_FPS).is_none() => {
                grooves.clone()
            }
            _ => {
                self.found_for = Some((surface.clone(), commits));
                let heights = heights(renderer, &texture, flipped).unwrap_or_else(|err| {
                    warn!("error reading the relief of the canvas: {err:?}");
                    Vec::new()
                });
                let grooves = Rc::new(Grooves::from_heights(GRID.0 as usize, &heights));
                self.grooves.insert(grooves).clone()
            }
        };
        Some(Relief {
            texture,
            flipped,
            grooves,
        })
    }
}

/// The buffer of a surface that shows all of it as is.
fn picture(renderer: &mut GlesRenderer, surface: &WlSurface) -> Option<(GlesTexture, bool)> {
    with_states(surface, |states| {
        import_surface(renderer, states).ok()?;
        let data = states.data_map.get::<RendererSurfaceStateUserData>()?;
        let data = data.lock().unwrap();
        let whole = data.view()?.src.size == data.buffer_size()?.to_f64();
        if !whole || data.buffer_transform() != Transform::Normal {
            return None;
        }
        let texture = data.texture::<GlesTexture>(renderer.context_id())?;
        // Those of other kinds, e.g. of videos, can't be sampled like this.
        if let Ok(dmabuf) = get_dmabuf(data.buffer()?) {
            let ordinary = Bind::<Dmabuf>::supported_formats(renderer)?;
            ordinary.contains(&dmabuf.format()).then_some(())?;
        }
        texture.format()?;
        Some((texture.clone(), texture.is_y_inverted()))
    })
}

fn heights(
    renderer: &mut GlesRenderer,
    picture: &GlesTexture,
    flipped: bool,
) -> anyhow::Result<Vec<f32>> {
    let size: Size<i32, Buffer> = Size::from(GRID);
    let target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, size)
        .context("error creating texture")?;
    let shaders = Shaders::get(renderer);
    let program = shaders.heights.clone().context("no shader")?;

    let mut pixels = vec![0u8; (size.w * size.h * 4) as usize];
    let complete = renderer.with_context(|gl| unsafe {
        with_framebuffer(gl, || {
            let cell = (1. / size.w as f32, 1. / size.h as f32);
            run_pass(gl, &program.0, cell, picture, &target);
            // Again, since reading needs the texture attached for both.
            set_target(gl, target.tex_id(), target.size());
            let complete = gl.CheckFramebufferStatus(ffi::FRAMEBUFFER) == ffi::FRAMEBUFFER_COMPLETE;
            if complete {
                gl.ReadPixels(
                    0,
                    0,
                    size.w,
                    size.h,
                    ffi::RGBA,
                    ffi::UNSIGNED_BYTE,
                    pixels.as_mut_ptr().cast(),
                );
            }
            complete
        })
    })?;
    ensure!(complete, "incomplete framebuffer");

    let row = (size.w * 4) as usize;
    let rows = pixels.chunks_exact(row);
    let to_heights = |row: &[u8]| -> Vec<f32> {
        row.chunks_exact(4)
            .map(|pixel| f32::from(pixel[0]) / 255.)
            .collect()
    };
    Ok(if flipped {
        rows.rev().flat_map(to_heights).collect()
    } else {
        rows.flat_map(to_heights).collect()
    })
}

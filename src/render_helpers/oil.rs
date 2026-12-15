//! Oil paint filter: an anisotropic Kuwahara filter.
//!
//! The filter runs in a small fixed number of passes:
//!
//! 1. Downsample the source by `downsample` (skipped when it's 1).
//! 2. Compute the structure tensor.
//! 3. Smooth the structure tensor and derive the local orientation and anisotropy.
//! 4. Run the anisotropic Kuwahara filter, then, for strokes longer than the default, smooth its
//!    result along the flow (line integral convolution).
//! 5. At full resolution, upsample the result with an edge-preserving best-match step and add the
//!    brush texture.
//!
//! Passes 2 to 4 run at the reduced resolution, which is where most of the cost is. The last pass
//! keeps the edges between paint patches crisp and the brush texture fine-grained.

use std::cell::Cell;
use std::cmp::max;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{ensure, Context as _};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::gles::{ffi, link_program, GlesError, GlesRenderer, GlesTexture};
use smithay::backend::renderer::{ContextId, Renderer as _, Texture as _};
use smithay::gpu_span_location;
use smithay::utils::{Buffer, Size};

use crate::render_helpers::shaders::Shaders;

/// Maximum kernel radius in reduced-resolution texels, matches `MAX_EXTENT / 2` in
/// `oil_kuwahara.frag`.
const MAX_RADIUS_TEXELS: f32 = 8.;
/// Size of the brush noise texture, matches `oil_noise.frag` and `oil_brush.frag`.
const NOISE_SIZE: i32 = 256;
/// Maximum streamline half-length in reduced-resolution texels, matches `MAX_STEPS` in
/// `oil_flow.frag`.
const FLOW_MAX_STEPS: f32 = 16.;
/// Maximum downsampling factor.
const MAX_DOWNSAMPLE: u8 = 4;

thread_local! {
    /// When a throttled oil effect needs a frame to catch up with its contents, if any.
    static CATCH_UP_DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };

    /// Per-output frame sequence numbers, to tell when an effect appears.
    static FRAMES: std::cell::RefCell<std::collections::HashMap<u64, u64>> =
        std::cell::RefCell::new(std::collections::HashMap::new());

    /// The frame being rendered.
    static CURRENT_FRAME: Cell<FrameId> = const { Cell::new(FrameId { output: 0, seq: 0 }) };
}

/// Identifies a rendered output frame.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FrameId {
    /// Identifies the output.
    pub output: u64,
    /// Sequence number of the frame on that output.
    pub seq: u64,
}

impl FrameId {
    /// Whether this frame directly follows `prev` on the same output (or is the same frame),
    /// i.e. whether something rendered in `prev` didn't miss any frame since.
    pub fn follows(self, prev: FrameId) -> bool {
        self.output == prev.output && self.seq.wrapping_sub(prev.seq) <= 1
    }
}

/// Starts a new frame for the output identified by `output`; call once per rendered output
/// frame.
pub fn next_frame(output: u64) {
    let seq = FRAMES.with_borrow_mut(|frames| {
        let seq = frames.entry(output).or_default();
        *seq = seq.wrapping_add(1);
        *seq
    });
    CURRENT_FRAME.set(FrameId { output, seq });
}

/// The frame being rendered.
pub fn current_frame() -> FrameId {
    CURRENT_FRAME.get()
}

/// Asks for a frame at `deadline`, so that a throttled oil effect can catch up with its contents
/// even if nothing else changes by then.
pub fn request_catch_up(deadline: Instant) {
    let deadline = CATCH_UP_DEADLINE
        .get()
        .map_or(deadline, |current| current.min(deadline));
    CATCH_UP_DEADLINE.set(Some(deadline));
}

/// Returns and clears the earliest requested catch-up frame time.
pub fn take_catch_up_request() -> Option<Instant> {
    CATCH_UP_DEADLINE.take()
}

/// Rate limiting of oil recomputation under continuous damage.
///
/// A painting doesn't need to follow the contents behind it at the full frame rate: in between
/// recomputes, the previous result is reused, and once the contents stop changing, the effect
/// catches up so that it settles on the exact result.
#[derive(Debug, Default)]
pub struct OilThrottle {
    /// When the oil was last recomputed.
    last: Cell<Option<Instant>>,
    /// Whether a recompute was skipped since.
    pending: Cell<bool>,
}

impl OilThrottle {
    /// When the next recompute is allowed, or `None` if it already is.
    pub fn next_recompute(&self, max_fps: u8) -> Option<Instant> {
        if max_fps == 0 {
            return None;
        }
        let interval = Duration::from_secs(1) / u32::from(max_fps);
        let next = self.last.get()? + interval;
        (Instant::now() < next).then_some(next)
    }

    pub fn is_pending(&self) -> bool {
        self.pending.get()
    }

    pub fn recomputed(&self) {
        self.last.set(Some(Instant::now()));
        self.pending.set(false);
    }

    pub fn skipped(&self, next_recompute: Instant) {
        self.pending.set(true);
        request_catch_up(next_recompute);
    }
}

/// Throttling decision for one frame.
#[derive(Debug, Clone)]
pub struct OilThrottleFrame {
    pub throttle: Rc<OilThrottle>,
    /// When the next recompute is allowed, or `None` if it already is.
    pub next_recompute: Option<Instant>,
    /// Whether the previous result may be reused even if the effect changed size, scaled to the
    /// new size. Useful during animations where the contents behind barely change.
    pub reuse_any_size: bool,
    /// Whether a skipped recompute should catch up later. Not needed when the contents behind
    /// are known not to change.
    pub catch_up: bool,
}

#[derive(Debug)]
pub struct Oil {
    program: OilProgram,
    /// Context ID of the renderer that created the program and the textures.
    renderer_context_id: ContextId<GlesTexture>,
    /// Textures, created lazily and stored here to avoid recreating them frequently.
    textures: Option<OilTextures>,
}

#[derive(Debug)]
struct OilTextures {
    /// Output texture, same size as the source.
    output: GlesTexture,
    /// Downsampled source, if downsampling.
    small: Option<GlesTexture>,
    /// Structure tensor.
    tensor: GlesTexture,
    /// Smoothed orientation and anisotropy.
    tfm: GlesTexture,
    /// Kuwahara result.
    filtered: GlesTexture,
    /// Kuwahara result smoothed along the flow, for longer strokes.
    flowed: GlesTexture,
    /// Random lattice values for the brush texture.
    noise: GlesTexture,
    /// Whether `noise` has been rendered.
    noise_ready: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OilOptions {
    pub radius: u8,
    pub sharpness: f64,
    pub downsample: u8,
    pub brush: f64,
    pub levels: u8,
    /// Length of the strokes relative to the default.
    pub stroke: f64,
}

impl Default for OilOptions {
    fn default() -> Self {
        Self::from(niri_config::Oil::default())
    }
}

impl From<niri_config::Oil> for OilOptions {
    fn from(config: niri_config::Oil) -> Self {
        Self {
            radius: config.radius,
            sharpness: config.sharpness,
            downsample: config.downsample,
            brush: config.brush,
            levels: config.levels,
            stroke: 1.,
        }
    }
}

impl OilOptions {
    /// Kernel radius in reduced-resolution texels.
    fn radius_texels(&self) -> f32 {
        let texels = f32::from(self.radius.max(1)) / self.downsample() as f32;
        texels.clamp(1., MAX_RADIUS_TEXELS)
    }

    fn downsample(&self) -> i32 {
        i32::from(self.downsample.clamp(1, MAX_DOWNSAMPLE))
    }
}

#[derive(Debug, Clone)]
pub struct OilProgram(Rc<OilProgramInner>);

#[derive(Debug)]
struct OilProgramInner {
    down: OilProgramInternal,
    tensor: OilProgramInternal,
    tfm: OilProgramInternal,
    kuwahara: OilProgramInternal,
    flow: OilProgramInternal,
    brush: OilProgramInternal,
    noise: OilProgramInternal,
}

#[derive(Debug)]
struct OilProgramInternal {
    program: ffi::types::GLuint,
    uniform_tex: ffi::types::GLint,
    uniform_tfm: ffi::types::GLint,
    uniform_filtered: ffi::types::GLint,
    uniform_small: ffi::types::GLint,
    uniform_noise: ffi::types::GLint,
    uniform_long_axis: ffi::types::GLint,
    uniform_stroke: ffi::types::GLint,
    uniform_texel: ffi::types::GLint,
    uniform_small_texel: ffi::types::GLint,
    uniform_offset: ffi::types::GLint,
    uniform_radius: ffi::types::GLint,
    uniform_sharpness: ffi::types::GLint,
    uniform_brush: ffi::types::GLint,
    uniform_levels: ffi::types::GLint,
    attrib_vert: ffi::types::GLint,
}

unsafe fn compile_program(gl: &ffi::Gles2, src: &str) -> Result<OilProgramInternal, GlesError> {
    let program = unsafe { link_program(gl, include_str!("shaders/blur.vert"), src)? };

    // Uniforms missing from a given shader get location -1, which glUniform* ignores.
    Ok(OilProgramInternal {
        program,
        uniform_tex: gl.GetUniformLocation(program, c"tex".as_ptr()),
        uniform_tfm: gl.GetUniformLocation(program, c"tfm".as_ptr()),
        uniform_filtered: gl.GetUniformLocation(program, c"filtered".as_ptr()),
        uniform_small: gl.GetUniformLocation(program, c"small".as_ptr()),
        uniform_noise: gl.GetUniformLocation(program, c"noise".as_ptr()),
        uniform_long_axis: gl.GetUniformLocation(program, c"long_axis".as_ptr()),
        uniform_stroke: gl.GetUniformLocation(program, c"stroke".as_ptr()),
        uniform_texel: gl.GetUniformLocation(program, c"texel".as_ptr()),
        uniform_small_texel: gl.GetUniformLocation(program, c"small_texel".as_ptr()),
        uniform_offset: gl.GetUniformLocation(program, c"offset".as_ptr()),
        uniform_radius: gl.GetUniformLocation(program, c"radius".as_ptr()),
        uniform_sharpness: gl.GetUniformLocation(program, c"sharpness".as_ptr()),
        uniform_brush: gl.GetUniformLocation(program, c"brush".as_ptr()),
        uniform_levels: gl.GetUniformLocation(program, c"levels".as_ptr()),
        attrib_vert: gl.GetAttribLocation(program, c"vert".as_ptr()),
    })
}

impl OilProgram {
    pub fn compile(renderer: &mut GlesRenderer) -> anyhow::Result<Self> {
        renderer
            .with_context(move |gl| unsafe {
                let down = compile_program(gl, include_str!("shaders/oil_down.frag"))
                    .context("error compiling oil_down shader")?;
                let tensor = compile_program(gl, include_str!("shaders/oil_tensor.frag"))
                    .context("error compiling oil_tensor shader")?;
                let tfm = compile_program(gl, include_str!("shaders/oil_tfm.frag"))
                    .context("error compiling oil_tfm shader")?;
                let kuwahara = compile_program(gl, include_str!("shaders/oil_kuwahara.frag"))
                    .context("error compiling oil_kuwahara shader")?;
                let flow = compile_program(gl, include_str!("shaders/oil_flow.frag"))
                    .context("error compiling oil_flow shader")?;
                let brush = compile_program(gl, include_str!("shaders/oil_brush.frag"))
                    .context("error compiling oil_brush shader")?;
                let noise = compile_program(gl, include_str!("shaders/oil_noise.frag"))
                    .context("error compiling oil_noise shader")?;
                Ok(Self(Rc::new(OilProgramInner {
                    down,
                    tensor,
                    tfm,
                    kuwahara,
                    flow,
                    brush,
                    noise,
                })))
            })
            .context("error making GL context current")?
    }

    pub fn destroy(self, renderer: &mut GlesRenderer) -> Result<(), GlesError> {
        renderer.with_context(move |gl| unsafe {
            gl.DeleteProgram(self.0.down.program);
            gl.DeleteProgram(self.0.tensor.program);
            gl.DeleteProgram(self.0.tfm.program);
            gl.DeleteProgram(self.0.kuwahara.program);
            gl.DeleteProgram(self.0.flow.program);
            gl.DeleteProgram(self.0.brush.program);
            gl.DeleteProgram(self.0.noise.program);
        })
    }
}

fn small_size(size: Size<i32, Buffer>, options: OilOptions) -> Size<i32, Buffer> {
    let d = options.downsample();
    Size::new(max(1, size.w / d), max(1, size.h / d))
}

impl Oil {
    pub fn new(renderer: &mut GlesRenderer) -> Option<Self> {
        let program = Shaders::get(renderer).oil.clone()?;
        Some(Self {
            program,
            renderer_context_id: renderer.context_id(),
            textures: None,
        })
    }

    pub fn context_id(&self) -> ContextId<GlesTexture> {
        self.renderer_context_id.clone()
    }

    pub fn prepare_textures(
        &mut self,
        mut create_texture: impl FnMut(Fourcc, Size<i32, Buffer>) -> Result<GlesTexture, GlesError>,
        source: &GlesTexture,
        options: OilOptions,
    ) -> anyhow::Result<()> {
        let _span = tracy_client::span!("Oil::prepare_textures");

        let size = source.size();
        let small = small_size(size, options);
        let downsample = options.downsample() > 1;

        if let Some(textures) = &mut self.textures {
            if textures.output.size() != size
                || textures.tensor.size() != small
                || textures.small.is_some() != downsample
            {
                trace!("recreating textures: size or downsampling changed");
                self.textures = None;
            } else if !textures.output.is_unique_reference() {
                debug!("recreating textures: not unique");
                self.textures = None;
            }
        }

        if self.textures.is_none() {
            let mut create =
                |size| create_texture(Fourcc::Abgr8888, size).context("error creating texture");
            self.textures = Some(OilTextures {
                output: create(size)?,
                small: downsample.then(|| create(small)).transpose()?,
                tensor: create(small)?,
                tfm: create(small)?,
                filtered: create(small)?,
                flowed: create(small)?,
                noise: create(Size::new(NOISE_SIZE, NOISE_SIZE))?,
                noise_ready: false,
            });
        }

        Ok(())
    }

    pub fn render(
        &mut self,
        renderer: &mut GlesRenderer,
        source: &GlesTexture,
        options: OilOptions,
    ) -> anyhow::Result<GlesTexture> {
        let _span = tracy_client::span!("Oil::render");
        trace!("rendering oil");

        ensure!(
            renderer.context_id() == self.renderer_context_id,
            "wrong renderer"
        );

        let textures = self.textures.as_mut().context("textures are missing")?;
        let size = source.size();
        let small = small_size(size, options);

        ensure!(
            textures.output.size() == size,
            "wrong output texture size: expected {size:?}, got {:?}",
            textures.output.size()
        );
        ensure!(
            textures.tensor.size() == small,
            "wrong intermediate texture size: expected {small:?}, got {:?}",
            textures.tensor.size()
        );
        ensure!(
            textures.output.is_unique_reference(),
            "output texture has a non-unique reference"
        );
        let noise_ready = textures.noise_ready;
        textures.noise_ready = true;
        let textures = &*textures;

        let program = &self.program.0;
        let radius = options.radius_texels();
        let sharpness = options.sharpness as f32;
        let brush = options.brush as f32;
        let levels = f32::from(options.levels);
        let stroke = options.stroke.clamp(0.25, 4.) as f32;

        renderer.with_profiled_context(gpu_span_location!("Oil::render"), |gl| unsafe {
            while gl.GetError() != ffi::NO_ERROR {}

            gl.Disable(ffi::BLEND);
            gl.Disable(ffi::SCISSOR_TEST);

            let mut fbo = 0;
            gl.GenFramebuffers(1, &mut fbo);
            gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, fbo);
            gl.BindBuffer(ffi::ARRAY_BUFFER, 0);

            let texel = [1. / small.w as f32, 1. / small.h as f32];

            // 0. Brush noise, once.
            if !noise_ready {
                let p = &program.noise;
                gl.UseProgram(p.program);
                draw(gl, p, &[], &textures.noise);
            }

            // 1. Downsample.
            let small_src = if let Some(small_tex) = &textures.small {
                let p = &program.down;
                gl.UseProgram(p.program);
                // A quarter of a destination pixel.
                gl.Uniform2f(p.uniform_offset, texel[0] * 0.25, texel[1] * 0.25);
                draw(gl, p, &[(source, CLAMP)], small_tex);
                small_tex
            } else {
                source
            };

            // 2. Structure tensor.
            let p = &program.tensor;
            gl.UseProgram(p.program);
            gl.Uniform2f(p.uniform_texel, texel[0], texel[1]);
            draw(gl, p, &[(small_src, CLAMP)], &textures.tensor);

            // 3. Orientation and anisotropy.
            let p = &program.tfm;
            gl.UseProgram(p.program);
            gl.Uniform2f(p.uniform_texel, texel[0], texel[1]);
            draw(gl, p, &[(&textures.tensor, CLAMP)], &textures.tfm);

            // 4. Kuwahara.
            let p = &program.kuwahara;
            gl.UseProgram(p.program);
            gl.Uniform1i(p.uniform_tfm, 1);
            gl.Uniform2f(p.uniform_texel, texel[0], texel[1]);
            gl.Uniform1f(p.uniform_radius, radius);
            gl.Uniform1f(p.uniform_sharpness, sharpness);
            gl.Uniform1f(p.uniform_stroke, stroke);
            let srcs = [(small_src, CLAMP), (&textures.tfm, CLAMP)];
            draw(gl, p, &srcs, &textures.filtered);

            // 4b. Longer strokes: smooth along the flow, over a streamline as long as the extra
            // stroke length.
            let flow_radius = (radius * (stroke - 1.) * 2.).min(FLOW_MAX_STEPS);
            let filtered = if flow_radius >= 1. {
                let p = &program.flow;
                gl.UseProgram(p.program);
                gl.Uniform1i(p.uniform_tfm, 1);
                gl.Uniform2f(p.uniform_texel, texel[0], texel[1]);
                gl.Uniform1f(p.uniform_radius, flow_radius);
                let srcs = [(&textures.filtered, CLAMP), (&textures.tfm, CLAMP)];
                draw(gl, p, &srcs, &textures.flowed);
                &textures.flowed
            } else {
                &textures.filtered
            };

            // 5. Upsample and brush texture, at full resolution.
            let p = &program.brush;
            gl.UseProgram(p.program);
            gl.Uniform1i(p.uniform_filtered, 1);
            gl.Uniform1i(p.uniform_tfm, 2);
            gl.Uniform1i(p.uniform_small, 3);
            gl.Uniform1i(p.uniform_noise, 4);
            gl.Uniform1f(p.uniform_stroke, stroke);
            if size.w >= size.h {
                gl.Uniform2f(p.uniform_long_axis, 1., 0.);
            } else {
                gl.Uniform2f(p.uniform_long_axis, 0., 1.);
            }
            gl.Uniform2f(p.uniform_texel, 1. / size.w as f32, 1. / size.h as f32);
            gl.Uniform2f(p.uniform_small_texel, texel[0], texel[1]);
            gl.Uniform1f(p.uniform_brush, brush);
            gl.Uniform1f(p.uniform_levels, levels);
            let srcs = [
                (source, CLAMP),
                (filtered, CLAMP),
                (&textures.tfm, CLAMP),
                (small_src, CLAMP),
                (&textures.noise, ffi::REPEAT),
            ];
            draw(gl, p, &srcs, &textures.output);

            gl.ActiveTexture(ffi::TEXTURE0);
            gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, 0);
            gl.DeleteFramebuffers(1, &fbo);
        })?;

        Ok(textures.output.clone())
    }
}

const CLAMP: ffi::types::GLenum = ffi::CLAMP_TO_EDGE;

/// Draws a full-size quad into `dst` sampling `srcs` from consecutive texture units, with the
/// given wrap modes.
///
/// The program must already be in use.
unsafe fn draw(
    gl: &ffi::Gles2,
    program: &OilProgramInternal,
    srcs: &[(&GlesTexture, ffi::types::GLenum)],
    dst: &GlesTexture,
) {
    let dst_size = dst.size();
    gl.Viewport(0, 0, dst_size.w, dst_size.h);

    gl.FramebufferTexture2D(
        ffi::DRAW_FRAMEBUFFER,
        ffi::COLOR_ATTACHMENT0,
        ffi::TEXTURE_2D,
        dst.tex_id(),
        0,
    );

    gl.Uniform1i(program.uniform_tex, 0);
    for (i, (src, wrap)) in srcs.iter().enumerate() {
        gl.ActiveTexture(ffi::TEXTURE0 + i as u32);
        gl.BindTexture(ffi::TEXTURE_2D, src.tex_id());
        gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MIN_FILTER, ffi::LINEAR as i32);
        gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MAG_FILTER, ffi::LINEAR as i32);
        gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_WRAP_S, *wrap as i32);
        gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_WRAP_T, *wrap as i32);
    }

    let vertices: [f32; 12] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0];
    gl.EnableVertexAttribArray(program.attrib_vert as u32);
    gl.VertexAttribPointer(
        program.attrib_vert as u32,
        2,
        ffi::FLOAT,
        ffi::FALSE,
        0,
        vertices.as_ptr().cast(),
    );

    gl.DrawArrays(ffi::TRIANGLES, 0, 6);

    gl.DisableVertexAttribArray(program.attrib_vert as u32);
}

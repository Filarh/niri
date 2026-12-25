//! Oil paint effect: repaints a picture with brush strokes.
//!
//! 1. Downsample the source.
//! 2. Compute its structure tensor, smooth it, and derive the flow of the picture and where it has
//!    detail. These passes run at a quarter of the resolution, so they are nearly free.
//! 3. Text would smear into blots of its color, so it's taken out of the picture that the strokes are
//!    planned on, and some of it is sketched back over them with a dry brush.
//! 4. Paint: an underpainting, then layers of curved strokes, from long and wide ones everywhere to
//!    finer ones only where there is detail.
//!
//! Strokes are strips of triangles placed and bent along the flow by the vertex shader, so a pixel
//! costs one lookup into an atlas of brush strokes per stroke that covers it, no matter how long
//! the strokes are.
//!
//! Hertzmann: "Painterly Rendering with Curved Brush Strokes of Multiple Sizes" (SIGGRAPH 1998);
//! Lu, Sander, Finkelstein: "Interactive Painterly Stylization of Images, Videos and 3D
//! Animations" (I3D 2010).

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

/// How much smaller the picture that the strokes are planned on is.
const DOWNSAMPLE: i32 = 4;
/// Size of the atlas of brush strokes, matches the four rows in `oil_brushes.frag`.
const ATLAS_SIZE: (i32, i32) = (256, 128);
/// Segments along a stroke.
const SEGMENTS: u16 = 6;
/// Vertices of a stroke: both sides of every segment boundary.
const STROKE_VERTICES: u16 = (SEGMENTS + 1) * 2;
/// Strokes per draw call, so that vertex indices fit into 16 bits.
const BATCH: u16 = 4096;
/// Size in pixels of the tiles that text is painted in.
const LETTERS_TILE: (u32, u32) = (32, 16);
/// Integers up to this are exact in highp floats, for the scattered stroke order.
const MAX_EXACT: u32 = 1 << 24;
/// Shortest time between recomputes per painted pixel, so that a big window with something moving
/// behind it doesn't take up the GPU: 10 fps for one megapixel. Small panels stay at `max-fps`.
const NANOS_PER_PIXEL: f64 = 100.;

/// A layer of strokes; sizes are in pixels for the default `radius`.
struct Layer {
    /// Grid cell, along and across the long axis of the surface.
    cell: (f64, f64),
    half_length: f64,
    half_width: f64,
    /// Detail below which strokes are left out.
    min_detail: f32,
}

const LAYERS: [Layer; 3] = [
    Layer {
        cell: (76., 18.),
        half_length: 57.5,
        half_width: 13.,
        min_detail: 0.,
    },
    Layer {
        cell: (48., 12.),
        half_length: 36.,
        half_width: 7.5,
        min_detail: 0.16,
    },
    Layer {
        cell: (30., 8.),
        half_length: 20.,
        half_width: 4.2,
        min_detail: 0.38,
    },
];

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
    ///
    /// `area` is the painted area in physical pixels: the cost grows with it, and so does the time
    /// between recomputes.
    pub fn next_recompute(&self, max_fps: u8, area: f64) -> Option<Instant> {
        if max_fps == 0 {
            return None;
        }
        let interval = Duration::from_secs(1) / u32::from(max_fps);
        let interval = interval.max(Duration::from_nanos((area * NANOS_PER_PIXEL) as u64));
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
    /// Downsampled source.
    small: GlesTexture,
    /// Structure tensor.
    tensor: GlesTexture,
    /// Smoothed orientation, anisotropy and detail.
    tfm: GlesTexture,
    /// Lightest and darkest source pixels, to tell text from its background.
    light: GlesTexture,
    dark: GlesTexture,
    /// Color of the text, and where it is: raw, and with stray marks left out.
    ink: GlesTexture,
    region: GlesTexture,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OilOptions {
    /// Size of the strokes; 8 is the default size.
    pub radius: u8,
    /// Strength of the relief.
    pub brush: f64,
    /// Length of the strokes relative to the default.
    pub stroke: f64,
    /// How visible text stays; 0 treats it like the rest of the picture.
    pub letters: f64,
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
            brush: config.brush,
            stroke: 1.,
            letters: config.letters,
        }
    }
}

#[derive(Debug, Clone)]
pub struct OilProgram(Rc<OilProgramInner>);

#[derive(Debug)]
struct OilProgramInner {
    down: PassProgram,
    tensor: PassProgram,
    tfm: PassProgram,
    copy: PassProgram,
    stroke: StrokeProgram,
    extreme: PassProgram,
    ink: PassProgram,
    region: PassProgram,
    clean: PassProgram,
    letters: LettersProgram,
    /// Atlas of brush strokes.
    atlas: ffi::types::GLuint,
    /// Vertices and indices of a batch of strokes.
    vertices: ffi::types::GLuint,
    indices: ffi::types::GLuint,
}

/// A program that fills its target with a function of one texture.
#[derive(Debug)]
struct PassProgram {
    program: ffi::types::GLuint,
    uniform_tex: ffi::types::GLint,
    uniform_texel: ffi::types::GLint,
    uniform_offset: ffi::types::GLint,
    uniform_pick: ffi::types::GLint,
    uniform_light: ffi::types::GLint,
    uniform_dark: ffi::types::GLint,
    uniform_ink: ffi::types::GLint,
    attrib_vert: ffi::types::GLint,
}

/// Paints text in tiles, which reuse the strips of the strokes.
#[derive(Debug)]
struct LettersProgram {
    program: ffi::types::GLuint,
    uniform_tex: ffi::types::GLint,
    uniform_clean: ffi::types::GLint,
    uniform_ink: ffi::types::GLint,
    uniform_brushes: ffi::types::GLint,
    uniform_size: ffi::types::GLint,
    uniform_grid: ffi::types::GLint,
    uniform_first: ffi::types::GLint,
    uniform_amount: ffi::types::GLint,
    attrib_vert: ffi::types::GLint,
}

#[derive(Debug)]
struct StrokeProgram {
    program: ffi::types::GLuint,
    uniform_tex: ffi::types::GLint,
    uniform_tfm: ffi::types::GLint,
    uniform_brushes: ffi::types::GLint,
    uniform_size: ffi::types::GLint,
    uniform_grid: ffi::types::GLint,
    uniform_stride: ffi::types::GLint,
    uniform_first: ffi::types::GLint,
    uniform_brush_size: ffi::types::GLint,
    uniform_long_axis: ffi::types::GLint,
    uniform_min_detail: ffi::types::GLint,
    uniform_seed: ffi::types::GLint,
    uniform_brush: ffi::types::GLint,
    attrib_vert: ffi::types::GLint,
}

impl PassProgram {
    unsafe fn compile(gl: &ffi::Gles2, src: &str) -> Result<Self, GlesError> {
        let program = unsafe { link_program(gl, include_str!("shaders/blur.vert"), src)? };

        // Uniforms missing from a given shader get location -1, which glUniform* ignores.
        Ok(Self {
            program,
            uniform_tex: gl.GetUniformLocation(program, c"tex".as_ptr()),
            uniform_texel: gl.GetUniformLocation(program, c"texel".as_ptr()),
            uniform_offset: gl.GetUniformLocation(program, c"offset".as_ptr()),
            uniform_pick: gl.GetUniformLocation(program, c"pick".as_ptr()),
            uniform_light: gl.GetUniformLocation(program, c"light".as_ptr()),
            uniform_dark: gl.GetUniformLocation(program, c"dark".as_ptr()),
            uniform_ink: gl.GetUniformLocation(program, c"ink".as_ptr()),
            attrib_vert: gl.GetAttribLocation(program, c"vert".as_ptr()),
        })
    }
}

impl StrokeProgram {
    unsafe fn compile(gl: &ffi::Gles2) -> Result<Self, GlesError> {
        let program = unsafe {
            link_program(
                gl,
                include_str!("shaders/oil_stroke.vert"),
                include_str!("shaders/oil_stroke.frag"),
            )?
        };

        Ok(Self {
            program,
            uniform_tex: gl.GetUniformLocation(program, c"tex".as_ptr()),
            uniform_tfm: gl.GetUniformLocation(program, c"tfm".as_ptr()),
            uniform_brushes: gl.GetUniformLocation(program, c"brushes".as_ptr()),
            uniform_size: gl.GetUniformLocation(program, c"size".as_ptr()),
            uniform_grid: gl.GetUniformLocation(program, c"grid".as_ptr()),
            uniform_stride: gl.GetUniformLocation(program, c"stride".as_ptr()),
            uniform_first: gl.GetUniformLocation(program, c"first".as_ptr()),
            uniform_brush_size: gl.GetUniformLocation(program, c"brush_size".as_ptr()),
            uniform_long_axis: gl.GetUniformLocation(program, c"long_axis".as_ptr()),
            uniform_min_detail: gl.GetUniformLocation(program, c"min_detail".as_ptr()),
            uniform_seed: gl.GetUniformLocation(program, c"seed".as_ptr()),
            uniform_brush: gl.GetUniformLocation(program, c"brush".as_ptr()),
            attrib_vert: gl.GetAttribLocation(program, c"vert".as_ptr()),
        })
    }
}

impl LettersProgram {
    unsafe fn compile(gl: &ffi::Gles2) -> Result<Self, GlesError> {
        let program = unsafe {
            link_program(
                gl,
                include_str!("shaders/oil_letters.vert"),
                include_str!("shaders/oil_letters.frag"),
            )?
        };

        Ok(Self {
            program,
            uniform_tex: gl.GetUniformLocation(program, c"tex".as_ptr()),
            uniform_clean: gl.GetUniformLocation(program, c"clean".as_ptr()),
            uniform_ink: gl.GetUniformLocation(program, c"ink".as_ptr()),
            uniform_brushes: gl.GetUniformLocation(program, c"brushes".as_ptr()),
            uniform_size: gl.GetUniformLocation(program, c"size".as_ptr()),
            uniform_grid: gl.GetUniformLocation(program, c"grid".as_ptr()),
            uniform_first: gl.GetUniformLocation(program, c"first".as_ptr()),
            uniform_amount: gl.GetUniformLocation(program, c"amount".as_ptr()),
            attrib_vert: gl.GetAttribLocation(program, c"vert".as_ptr()),
        })
    }
}

impl OilProgram {
    pub fn compile(renderer: &mut GlesRenderer) -> anyhow::Result<Self> {
        renderer
            .with_context(move |gl| unsafe {
                let down = PassProgram::compile(gl, include_str!("shaders/oil_down.frag"))
                    .context("error compiling oil_down shader")?;
                let tensor = PassProgram::compile(gl, include_str!("shaders/oil_tensor.frag"))
                    .context("error compiling oil_tensor shader")?;
                let tfm = PassProgram::compile(gl, include_str!("shaders/oil_tfm.frag"))
                    .context("error compiling oil_tfm shader")?;
                let copy = PassProgram::compile(gl, include_str!("shaders/oil_copy.frag"))
                    .context("error compiling oil_copy shader")?;
                let stroke =
                    StrokeProgram::compile(gl).context("error compiling oil_stroke shader")?;
                let extreme = PassProgram::compile(gl, include_str!("shaders/oil_extreme.frag"))
                    .context("error compiling oil_extreme shader")?;
                let ink = PassProgram::compile(gl, include_str!("shaders/oil_ink.frag"))
                    .context("error compiling oil_ink shader")?;
                let region = PassProgram::compile(gl, include_str!("shaders/oil_region.frag"))
                    .context("error compiling oil_region shader")?;
                let clean = PassProgram::compile(gl, include_str!("shaders/oil_clean.frag"))
                    .context("error compiling oil_clean shader")?;
                let letters =
                    LettersProgram::compile(gl).context("error compiling oil_letters shader")?;
                let brushes = PassProgram::compile(gl, include_str!("shaders/oil_brushes.frag"))
                    .context("error compiling oil_brushes shader")?;

                let atlas = paint_atlas(gl, &brushes);
                gl.DeleteProgram(brushes.program);
                let (vertices, indices) = create_strips(gl);

                Ok(Self(Rc::new(OilProgramInner {
                    down,
                    tensor,
                    tfm,
                    copy,
                    stroke,
                    extreme,
                    ink,
                    region,
                    clean,
                    letters,
                    atlas,
                    vertices,
                    indices,
                })))
            })
            .context("error making GL context current")?
    }

    pub fn destroy(self, renderer: &mut GlesRenderer) -> Result<(), GlesError> {
        renderer.with_context(move |gl| unsafe {
            gl.DeleteProgram(self.0.down.program);
            gl.DeleteProgram(self.0.tensor.program);
            gl.DeleteProgram(self.0.tfm.program);
            gl.DeleteProgram(self.0.copy.program);
            gl.DeleteProgram(self.0.stroke.program);
            gl.DeleteProgram(self.0.extreme.program);
            gl.DeleteProgram(self.0.ink.program);
            gl.DeleteProgram(self.0.region.program);
            gl.DeleteProgram(self.0.clean.program);
            gl.DeleteProgram(self.0.letters.program);
            gl.DeleteTextures(1, &self.0.atlas);
            gl.DeleteBuffers(1, &self.0.vertices);
            gl.DeleteBuffers(1, &self.0.indices);
        })
    }
}

/// Paints the atlas of brush strokes, once per renderer.
unsafe fn paint_atlas(gl: &ffi::Gles2, program: &PassProgram) -> ffi::types::GLuint {
    let (w, h) = ATLAS_SIZE;

    let mut prev_fbo = 0;
    gl.GetIntegerv(ffi::DRAW_FRAMEBUFFER_BINDING, &mut prev_fbo);
    let mut prev_viewport = [0; 4];
    gl.GetIntegerv(ffi::VIEWPORT, prev_viewport.as_mut_ptr());

    let mut tex = 0;
    gl.GenTextures(1, &mut tex);
    gl.ActiveTexture(ffi::TEXTURE0);
    gl.BindTexture(ffi::TEXTURE_2D, tex);
    gl.TexImage2D(
        ffi::TEXTURE_2D,
        0,
        ffi::RGBA as i32,
        w,
        h,
        0,
        ffi::RGBA,
        ffi::UNSIGNED_BYTE,
        std::ptr::null(),
    );
    for (name, value) in [
        (ffi::TEXTURE_MIN_FILTER, ffi::LINEAR_MIPMAP_LINEAR),
        (ffi::TEXTURE_MAG_FILTER, ffi::LINEAR),
        (ffi::TEXTURE_WRAP_S, ffi::CLAMP_TO_EDGE),
        (ffi::TEXTURE_WRAP_T, ffi::CLAMP_TO_EDGE),
    ] {
        gl.TexParameteri(ffi::TEXTURE_2D, name, value as i32);
    }

    let mut fbo = 0;
    gl.GenFramebuffers(1, &mut fbo);
    gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, fbo);
    gl.Disable(ffi::BLEND);
    gl.Disable(ffi::SCISSOR_TEST);
    gl.UseProgram(program.program);
    set_target(gl, tex, Size::new(w, h));
    draw_quad(gl, program.attrib_vert);

    // Strokes are much narrower on screen than in the atlas.
    gl.BindTexture(ffi::TEXTURE_2D, tex);
    gl.GenerateMipmap(ffi::TEXTURE_2D);
    gl.BindTexture(ffi::TEXTURE_2D, 0);

    gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, prev_fbo as u32);
    gl.DeleteFramebuffers(1, &fbo);
    let [x, y, w, h] = prev_viewport;
    gl.Viewport(x, y, w, h);

    tex
}

/// Creates the vertex and index buffers with the strips of a batch of strokes.
///
/// Vertices are (stroke index, position along the stroke, side of the stroke).
unsafe fn create_strips(gl: &ffi::Gles2) -> (ffi::types::GLuint, ffi::types::GLuint) {
    let vertices: Vec<[f32; 3]> = (0..BATCH)
        .flat_map(|stroke| (0..=SEGMENTS).map(move |along| (stroke, along)))
        .flat_map(|(stroke, along)| {
            let along = f32::from(along) * 2. / f32::from(SEGMENTS) - 1.;
            [-1., 1.].map(|side| [f32::from(stroke), along, side])
        })
        .collect();
    let indices: Vec<[u16; 6]> = (0..BATCH)
        .flat_map(|stroke| (0..SEGMENTS).map(move |s| stroke * STROKE_VERTICES + s * 2))
        .map(|v| [v, v + 1, v + 2, v + 1, v + 3, v + 2])
        .collect();

    let mut buffers = [0; 2];
    gl.GenBuffers(2, buffers.as_mut_ptr());
    gl.BindBuffer(ffi::ARRAY_BUFFER, buffers[0]);
    gl.BufferData(
        ffi::ARRAY_BUFFER,
        std::mem::size_of_val(&vertices[..]) as isize,
        vertices.as_ptr().cast(),
        ffi::STATIC_DRAW,
    );
    gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
    gl.BindBuffer(ffi::ELEMENT_ARRAY_BUFFER, buffers[1]);
    gl.BufferData(
        ffi::ELEMENT_ARRAY_BUFFER,
        std::mem::size_of_val(&indices[..]) as isize,
        indices.as_ptr().cast(),
        ffi::STATIC_DRAW,
    );
    gl.BindBuffer(ffi::ELEMENT_ARRAY_BUFFER, 0);

    (buffers[0], buffers[1])
}

fn small_size(size: Size<i32, Buffer>) -> Size<i32, Buffer> {
    Size::new(max(1, size.w / DOWNSAMPLE), max(1, size.h / DOWNSAMPLE))
}

/// Finds a step that visits all of `count` cells in a scattered order.
fn scattered_stride(count: u32) -> u32 {
    fn gcd(a: u32, b: u32) -> u32 {
        if b == 0 {
            a
        } else {
            gcd(b, a % b)
        }
    }

    // The golden ratio spreads consecutive strokes evenly.
    let golden = (f64::from(count) * 0.618) as u32;
    let mut stride = golden.min(MAX_EXACT / count.max(1)).max(1);
    while gcd(stride, count) != 1 {
        stride -= 1;
    }
    stride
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
    ) -> anyhow::Result<()> {
        let _span = tracy_client::span!("Oil::prepare_textures");

        let size = source.size();
        let small = small_size(size);
        let mut create =
            |size| create_texture(Fourcc::Abgr8888, size).context("error creating texture");

        match &mut self.textures {
            Some(textures) if textures.output.size() == size => {
                // The previous result is still being shown, e.g. fading out.
                if !textures.output.is_unique_reference() {
                    trace!("recreating output texture: not unique");
                    textures.output = create(size)?;
                }
            }
            textures => {
                trace!("creating textures for {size:?}");
                *textures = None;
                *textures = Some(OilTextures {
                    output: create(size)?,
                    small: create(small)?,
                    tensor: create(small)?,
                    tfm: create(small)?,
                    light: create(small)?,
                    dark: create(small)?,
                    ink: create(small)?,
                    region: create(Size::new(max(1, small.w / 2), max(1, small.h / 2)))?,
                });
            }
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

        ensure!(
            textures.output.size() == size,
            "wrong output texture size: expected {size:?}, got {:?}",
            textures.output.size()
        );
        ensure!(
            textures.output.is_unique_reference(),
            "output texture has a non-unique reference"
        );
        let textures = &*textures;
        let small = textures.small.size();
        let program = &self.program.0;

        renderer.with_profiled_context(gpu_span_location!("Oil::render"), |gl| unsafe {
            while gl.GetError() != ffi::NO_ERROR {}

            gl.Disable(ffi::BLEND);
            gl.Disable(ffi::SCISSOR_TEST);

            let mut fbo = 0;
            gl.GenFramebuffers(1, &mut fbo);
            gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, fbo);

            let texel = (1. / small.w as f32, 1. / small.h as f32);
            if options.letters > 0. {
                separate_text(gl, program, texel, source, textures);
            } else {
                run_pass(gl, &program.down, texel, source, &textures.small);
            }
            run_pass(
                gl,
                &program.tensor,
                texel,
                &textures.small,
                &textures.tensor,
            );
            run_pass(gl, &program.tfm, texel, &textures.tensor, &textures.tfm);
            run_pass(gl, &program.copy, texel, &textures.small, &textures.output);
            paint_strokes(gl, program, textures, options);
            if options.letters > 0. {
                paint_letters(gl, program, source, textures, options);
            }

            gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, 0);
            gl.DeleteFramebuffers(1, &fbo);
        })?;

        Ok(textures.output.clone())
    }
}

/// Paints the layers of strokes over the underpainting, into the bound framebuffer.
unsafe fn paint_strokes(
    gl: &ffi::Gles2,
    program: &OilProgramInner,
    textures: &OilTextures,
    options: OilOptions,
) {
    let size = textures.output.size();
    let landscape = size.w >= size.h;
    let scale = f64::from(options.radius.max(2)) / 8.;
    let stroke = options.stroke.clamp(0.25, 4.);

    let p = &program.stroke;
    gl.UseProgram(p.program);
    gl.Uniform1i(p.uniform_tex, 0);
    gl.Uniform1i(p.uniform_tfm, 1);
    gl.Uniform1i(p.uniform_brushes, 2);
    gl.Uniform2f(p.uniform_size, size.w as f32, size.h as f32);
    gl.Uniform1f(p.uniform_brush, options.brush as f32);
    if landscape {
        gl.Uniform2f(p.uniform_long_axis, 1., 0.);
    } else {
        gl.Uniform2f(p.uniform_long_axis, 0., 1.);
    }

    bind_texture(gl, 0, &textures.small);
    bind_texture(gl, 1, &textures.tfm);
    gl.ActiveTexture(ffi::TEXTURE2);
    gl.BindTexture(ffi::TEXTURE_2D, program.atlas);

    for (i, layer) in LAYERS.iter().enumerate() {
        let (along, across) = layer.cell;
        let (cell_w, cell_h) = if landscape {
            (along, across)
        } else {
            (across, along)
        };
        let cols = (f64::from(size.w) / (cell_w * scale)).ceil().max(1.) as u32;
        let rows = (f64::from(size.h) / (cell_h * scale)).ceil().max(1.) as u32;
        let count = cols * rows;

        gl.Uniform2f(p.uniform_grid, cols as f32, rows as f32);
        gl.Uniform1f(p.uniform_stride, scattered_stride(count) as f32);
        gl.Uniform2f(
            p.uniform_brush_size,
            (layer.half_length * scale * stroke) as f32,
            (layer.half_width * scale) as f32,
        );
        gl.Uniform1f(p.uniform_min_detail, layer.min_detail);
        gl.Uniform1f(p.uniform_seed, i as f32 * 19.);

        draw_strips(gl, program, p.attrib_vert, p.uniform_first, count);
    }

    gl.BindTexture(ffi::TEXTURE_2D, 0);
    gl.ActiveTexture(ffi::TEXTURE0);
}

/// Finds the text in `source` and downsamples `source` without it.
unsafe fn separate_text(
    gl: &ffi::Gles2,
    program: &OilProgramInner,
    texel: (f32, f32),
    source: &GlesTexture,
    textures: &OilTextures,
) {
    gl.UseProgram(program.extreme.program);
    gl.Uniform1f(program.extreme.uniform_pick, 1.);
    run_pass(gl, &program.extreme, texel, source, &textures.light);
    gl.Uniform1f(program.extreme.uniform_pick, -1.);
    run_pass(gl, &program.extreme, texel, source, &textures.dark);

    bind_texture(gl, 1, &textures.dark);
    run_pass(gl, &program.ink, texel, &textures.light, &textures.ink);
    bind_texture(gl, 2, &textures.ink);
    run_pass(
        gl,
        &program.region,
        texel,
        &textures.light,
        &textures.region,
    );
    bind_texture(gl, 2, &textures.region);
    run_pass(gl, &program.clean, texel, &textures.light, &textures.small);
}

/// Paints the text of `source` over the strokes, into the bound framebuffer.
unsafe fn paint_letters(
    gl: &ffi::Gles2,
    program: &OilProgramInner,
    source: &GlesTexture,
    textures: &OilTextures,
    options: OilOptions,
) {
    let size = textures.output.size();
    let cols = (size.w as u32).div_ceil(LETTERS_TILE.0);
    let rows = (size.h as u32).div_ceil(LETTERS_TILE.1);

    let p = &program.letters;
    gl.UseProgram(p.program);
    gl.Uniform1i(p.uniform_tex, 0);
    gl.Uniform1i(p.uniform_clean, 1);
    gl.Uniform1i(p.uniform_ink, 2);
    gl.Uniform1i(p.uniform_brushes, 3);
    gl.Uniform2f(p.uniform_size, size.w as f32, size.h as f32);
    gl.Uniform2f(p.uniform_grid, cols as f32, rows as f32);
    gl.Uniform1f(p.uniform_amount, options.letters.min(1.) as f32);

    bind_texture(gl, 0, source);
    bind_texture(gl, 1, &textures.small);
    bind_texture(gl, 2, &textures.region);
    gl.ActiveTexture(ffi::TEXTURE3);
    gl.BindTexture(ffi::TEXTURE_2D, program.atlas);

    draw_strips(gl, program, p.attrib_vert, p.uniform_first, cols * rows);

    gl.BindTexture(ffi::TEXTURE_2D, 0);
    gl.ActiveTexture(ffi::TEXTURE0);
}

/// Draws `count` strips, blended with premultiplied alpha. The program must already be in use.
unsafe fn draw_strips(
    gl: &ffi::Gles2,
    program: &OilProgramInner,
    attrib_vert: ffi::types::GLint,
    uniform_first: ffi::types::GLint,
    count: u32,
) {
    gl.Enable(ffi::BLEND);
    gl.BlendEquation(ffi::FUNC_ADD);
    gl.BlendFunc(ffi::ONE, ffi::ONE_MINUS_SRC_ALPHA);

    gl.BindBuffer(ffi::ARRAY_BUFFER, program.vertices);
    gl.BindBuffer(ffi::ELEMENT_ARRAY_BUFFER, program.indices);
    let attrib = attrib_vert as u32;
    gl.EnableVertexAttribArray(attrib);
    gl.VertexAttribPointer(attrib, 3, ffi::FLOAT, ffi::FALSE, 0, std::ptr::null());

    for first in (0..count).step_by(usize::from(BATCH)) {
        let strips = (count - first).min(u32::from(BATCH));
        gl.Uniform1f(uniform_first, first as f32);
        gl.DrawElements(
            ffi::TRIANGLES,
            (strips * u32::from(SEGMENTS) * 6) as i32,
            ffi::UNSIGNED_SHORT,
            std::ptr::null(),
        );
    }

    gl.DisableVertexAttribArray(attrib);
    gl.BindBuffer(ffi::ELEMENT_ARRAY_BUFFER, 0);
    gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
    gl.Disable(ffi::BLEND);
}

/// Fills `dst` with the result of `program` on `src`; `texel` is the size of one texel of the
/// downsampled picture.
unsafe fn run_pass(
    gl: &ffi::Gles2,
    program: &PassProgram,
    texel: (f32, f32),
    src: &GlesTexture,
    dst: &GlesTexture,
) {
    gl.UseProgram(program.program);
    gl.Uniform1i(program.uniform_tex, 0);
    gl.Uniform1i(program.uniform_light, 0);
    gl.Uniform1i(program.uniform_dark, 1);
    gl.Uniform1i(program.uniform_ink, 2);
    gl.Uniform2f(program.uniform_texel, texel.0, texel.1);
    // A quarter of a destination pixel.
    gl.Uniform2f(program.uniform_offset, texel.0 * 0.25, texel.1 * 0.25);
    bind_texture(gl, 0, src);
    set_target(gl, dst.tex_id(), dst.size());
    draw_quad(gl, program.attrib_vert);
}

unsafe fn bind_texture(gl: &ffi::Gles2, unit: u32, texture: &GlesTexture) {
    gl.ActiveTexture(ffi::TEXTURE0 + unit);
    gl.BindTexture(ffi::TEXTURE_2D, texture.tex_id());
    for (name, value) in [
        (ffi::TEXTURE_MIN_FILTER, ffi::LINEAR),
        (ffi::TEXTURE_MAG_FILTER, ffi::LINEAR),
        (ffi::TEXTURE_WRAP_S, ffi::CLAMP_TO_EDGE),
        (ffi::TEXTURE_WRAP_T, ffi::CLAMP_TO_EDGE),
    ] {
        gl.TexParameteri(ffi::TEXTURE_2D, name, value as i32);
    }
}

/// Attaches a texture to the bound framebuffer.
unsafe fn set_target(gl: &ffi::Gles2, tex: ffi::types::GLuint, size: Size<i32, Buffer>) {
    gl.Viewport(0, 0, size.w, size.h);
    gl.FramebufferTexture2D(
        ffi::DRAW_FRAMEBUFFER,
        ffi::COLOR_ATTACHMENT0,
        ffi::TEXTURE_2D,
        tex,
        0,
    );
}

/// Draws a full-size quad. The program must already be in use.
unsafe fn draw_quad(gl: &ffi::Gles2, attrib_vert: ffi::types::GLint) {
    let vertices: [f32; 12] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0];
    gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
    gl.EnableVertexAttribArray(attrib_vert as u32);
    gl.VertexAttribPointer(
        attrib_vert as u32,
        2,
        ffi::FLOAT,
        ffi::FALSE,
        0,
        vertices.as_ptr().cast(),
    );
    gl.DrawArrays(ffi::TRIANGLES, 0, 6);
    gl.DisableVertexAttribArray(attrib_vert as u32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stride_visits_every_stroke_once() {
        for count in [1, 2, 3, 18, 774, 4416, 8640, 35000] {
            let stride = scattered_stride(count);
            assert!(u64::from(stride) * u64::from(count) <= u64::from(MAX_EXACT));
            let mut seen = vec![false; count as usize];
            for i in 0..count {
                seen[((i * stride) % count) as usize] = true;
            }
            assert!(seen.iter().all(|x| *x), "count {count}, stride {stride}");
        }
    }

    #[test]
    fn big_paintings_recompute_less_often() {
        let throttle = OilThrottle::default();
        assert!(throttle.next_recompute(30, 1e6).is_none());
        throttle.recomputed();
        let small = throttle.next_recompute(30, 46_000.).unwrap();
        let big = throttle.next_recompute(30, 1e6).unwrap();
        assert!(big > small + Duration::from_millis(50));
        assert!(throttle.next_recompute(0, 1e6).is_none());
    }
}

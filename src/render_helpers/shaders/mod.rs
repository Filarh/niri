use std::cell::RefCell;
use std::rc::Rc;

use glam::Mat3;
use smithay::backend::renderer::gles::{
    GlesError, GlesFrame, GlesRenderer, GlesTexProgram, Uniform, UniformName, UniformType,
    UniformValue,
};

use super::renderer::NiriRenderer;
use super::shader_element::ShaderProgram;
use crate::render_helpers::blur::BlurProgram;
use crate::render_helpers::canvas_relief::HeightsProgram;
use crate::render_helpers::ink::SmoothProgram;
use crate::render_helpers::light;
use crate::render_helpers::oil::OilProgram;
use crate::render_helpers::sketch::SketchProgram;

pub struct Shaders {
    pub border: Option<ShaderProgram>,
    pub ink: Option<ShaderProgram>,
    /// Sums up the blots that `ink` shows.
    pub ink_smooth: Option<SmoothProgram>,
    /// Reads the relief of the picture that `ink` runs over.
    pub heights: Option<Rc<HeightsProgram>>,
    pub shadow: Option<ShaderProgram>,
    pub clipped_surface: Option<GlesTexProgram>,
    /// `clipped_surface` with text painted with a brush.
    pub clipped_surface_oil_text: Option<GlesTexProgram>,
    /// `clipped_surface` for a header that blends into the content below it.
    pub clipped_surface_header: Option<GlesTexProgram>,
    pub postprocess_and_clip: Option<GlesTexProgram>,
    /// `postprocess_and_clip` additionally masked by the alpha of the `niri_mask` texture, and
    /// painted in along brush strokes by `niri_reveal`.
    pub postprocess_clip_and_mask: Option<GlesTexProgram>,
    /// `postprocess_and_clip` painted in along brush strokes by `niri_reveal`.
    pub postprocess_clip_and_reveal: Option<GlesTexProgram>,
    /// The picture around the paint of an effect.
    pub ground: Option<GlesTexProgram>,
    /// `ground` that leaves out what paint hides. The light looks at the slopes around it, so it's
    /// only for where that doesn't reach.
    pub ground_out_of_light: Option<GlesTexProgram>,
    pub resize: Option<ShaderProgram>,
    pub gradient_fade: Option<GlesTexProgram>,
    pub blur: Option<BlurProgram>,
    pub oil: Option<OilProgram>,
    /// Sketches the patch of oil around a surface.
    pub sketch: Option<SketchProgram>,
    pub custom_resize: RefCell<Option<ShaderProgram>>,
    pub custom_close: RefCell<Option<ShaderProgram>>,
    pub custom_open: RefCell<Option<ShaderProgram>>,
}

#[derive(Debug, Clone, Copy)]
pub enum ProgramType {
    Border,
    Ink,
    Shadow,
    Resize,
    Close,
    Open,
}

/// Adds the uniforms of `relief.frag`.
fn with_light(names: &[UniformName<'static>]) -> Vec<UniformName<'static>> {
    names
        .iter()
        .cloned()
        .chain(light::uniform_names())
        .collect()
}

impl Shaders {
    fn compile(renderer: &mut GlesRenderer) -> Self {
        let _span = tracy_client::span!("Shaders::compile");

        let border = ShaderProgram::compile(
            renderer,
            concat!(
                include_str!("border.frag"),
                include_str!("noise.frag"),
                include_str!("rounding_alpha.frag"),
                include_str!("relief.frag")
            ),
            &with_light(&[
                UniformName::new("colorspace", UniformType::_1f),
                UniformName::new("hue_interpolation", UniformType::_1f),
                UniformName::new("color_from", UniformType::_4f),
                UniformName::new("color_to", UniformType::_4f),
                UniformName::new("grad_offset", UniformType::_2f),
                UniformName::new("grad_width", UniformType::_1f),
                UniformName::new("grad_vec", UniformType::_2f),
                UniformName::new("input_to_geo", UniformType::Matrix3x3),
                UniformName::new("geo_size", UniformType::_2f),
                UniformName::new("outer_radius", UniformType::_4f),
                UniformName::new("border_width", UniformType::_1f),
            ]),
            &[],
        )
        .map_err(|err| {
            warn!("error compiling border shader: {err:?}");
        })
        .ok();

        let ink = ShaderProgram::compile(
            renderer,
            concat!(
                include_str!("ink.frag"),
                include_str!("noise.frag"),
                include_str!("relief.frag")
            ),
            &with_light(&[
                UniformName::new("canvas_size", UniformType::_2f),
                UniformName::new("texel", UniformType::_2f),
                UniformName::new("thin", UniformType::_1f),
                UniformName::new("creep", UniformType::_1f),
                UniformName::new("low", UniformType::_3f),
                UniformName::new("high", UniformType::_3f),
                UniformName::new("peak", UniformType::_3f),
                UniformName::new("deep", UniformType::_3f),
                UniformName::new("relief_on", UniformType::_1f),
                UniformName::new("relief_flip", UniformType::_1f),
            ]),
            &["ink", "relief"],
        )
        .map_err(|err| {
            warn!("error compiling ink shader: {err:?}");
        })
        .ok();

        let ink_smooth = SmoothProgram::compile(renderer)
            .map_err(|err| {
                warn!("error compiling ink smoothing shader: {err:?}");
            })
            .ok();

        let heights = HeightsProgram::compile(renderer)
            .map(Rc::new)
            .map_err(|err| {
                warn!("error compiling heights shader: {err:?}");
            })
            .ok();

        let shadow = ShaderProgram::compile(
            renderer,
            concat!(
                include_str!("shadow.frag"),
                include_str!("noise.frag"),
                include_str!("rounding_alpha.frag")
            ),
            &[
                UniformName::new("shadow_color", UniformType::_4f),
                UniformName::new("sigma", UniformType::_1f),
                UniformName::new("input_to_geo", UniformType::Matrix3x3),
                UniformName::new("geo_size", UniformType::_2f),
                UniformName::new("corner_radius", UniformType::_4f),
                UniformName::new("window_input_to_geo", UniformType::Matrix3x3),
                UniformName::new("window_geo_size", UniformType::_2f),
                UniformName::new("window_corner_radius", UniformType::_4f),
            ],
            &[],
        )
        .map_err(|err| {
            warn!("error compiling shadow shader: {err:?}");
        })
        .ok();

        let clipped_surface = renderer
            .compile_custom_texture_shader(
                concat!(
                    include_str!("clipped_surface.frag"),
                    include_str!("noise.frag"),
                    include_str!("rounding_alpha.frag"),
                    include_str!("relief.frag"),
                    "\nvec4 postprocess(vec4 color) { return color; }",
                ),
                &with_light(&[
                    UniformName::new("niri_scale", UniformType::_1f),
                    UniformName::new("geo_size", UniformType::_2f),
                    UniformName::new("corner_radius", UniformType::_4f),
                    UniformName::new("input_to_geo", UniformType::Matrix3x3),
                ]),
            )
            .map_err(|err| {
                warn!("error compiling clipped surface shader: {err:?}");
            })
            .ok();

        let clipped_surface_oil_text = renderer
            .compile_custom_texture_shader(
                [
                    include_str!("clipped_surface.frag")
                        .replace("//_DEFINES_", "//_DEFINES_\n#define NIRI_OIL_TEXT"),
                    include_str!("noise.frag").to_owned(),
                    include_str!("rounding_alpha.frag").to_owned(),
                    include_str!("relief.frag").to_owned(),
                    include_str!("oil_text.frag").to_owned(),
                    "\nvec4 postprocess(vec4 color) { return color; }".to_owned(),
                ]
                .concat(),
                &with_light(&[
                    UniformName::new("niri_scale", UniformType::_1f),
                    UniformName::new("geo_size", UniformType::_2f),
                    UniformName::new("corner_radius", UniformType::_4f),
                    UniformName::new("input_to_geo", UniformType::Matrix3x3),
                    UniformName::new("niri_texel", UniformType::_2f),
                    UniformName::new("oil_text", UniformType::_1f),
                ]),
            )
            .map_err(|err| {
                warn!("error compiling clipped surface oil text shader: {err:?}");
            })
            .ok();

        let clipped_surface_header = renderer
            .compile_custom_texture_shader(
                [
                    include_str!("clipped_surface.frag")
                        .replace("//_DEFINES_", "//_DEFINES_\n#define NIRI_HEADER"),
                    include_str!("noise.frag").to_owned(),
                    include_str!("rounding_alpha.frag").to_owned(),
                    include_str!("relief.frag").to_owned(),
                    "\nvec4 postprocess(vec4 color) { return color; }".to_owned(),
                ]
                .concat(),
                &with_light(&[
                    UniformName::new("niri_scale", UniformType::_1f),
                    UniformName::new("geo_size", UniformType::_2f),
                    UniformName::new("corner_radius", UniformType::_4f),
                    UniformName::new("input_to_geo", UniformType::Matrix3x3),
                    UniformName::new("niri_content", UniformType::_1i),
                    UniformName::new("geo_to_content", UniformType::Matrix3x3),
                    UniformName::new("header_height", UniformType::_1f),
                ]),
            )
            .map_err(|err| {
                warn!("error compiling clipped surface header shader: {err:?}");
            })
            .ok();

        let postprocess_and_clip = renderer
            .compile_custom_texture_shader(
                concat!(
                    include_str!("clipped_surface.frag"),
                    include_str!("noise.frag"),
                    include_str!("rounding_alpha.frag"),
                    include_str!("relief.frag"),
                    include_str!("postprocess.frag"),
                ),
                &with_light(&[
                    UniformName::new("niri_scale", UniformType::_1f),
                    UniformName::new("geo_size", UniformType::_2f),
                    UniformName::new("corner_radius", UniformType::_4f),
                    UniformName::new("input_to_geo", UniformType::Matrix3x3),
                    UniformName::new("noise", UniformType::_1f),
                    UniformName::new("saturation", UniformType::_1f),
                    UniformName::new("bg_color", UniformType::_4f),
                    UniformName::new("oil_tint", UniformType::_4f),
                ]),
            )
            .map_err(|err| {
                warn!("error compiling postprocess_and_clip shader: {err:?}");
            })
            .ok();

        let postprocess_clip_and_mask = renderer
            .compile_custom_texture_shader(
                [
                    include_str!("clipped_surface.frag").replace(
                        "//_DEFINES_",
                        "//_DEFINES_\n#define NIRI_MASK\n#define NIRI_REVEAL",
                    ),
                    include_str!("noise.frag").to_owned(),
                    include_str!("rounding_alpha.frag").to_owned(),
                    include_str!("relief.frag").to_owned(),
                    include_str!("postprocess.frag").to_owned(),
                ]
                .concat(),
                &with_light(&[
                    UniformName::new("niri_scale", UniformType::_1f),
                    UniformName::new("geo_size", UniformType::_2f),
                    UniformName::new("corner_radius", UniformType::_4f),
                    UniformName::new("input_to_geo", UniformType::Matrix3x3),
                    UniformName::new("noise", UniformType::_1f),
                    UniformName::new("saturation", UniformType::_1f),
                    UniformName::new("bg_color", UniformType::_4f),
                    UniformName::new("oil_tint", UniformType::_4f),
                    UniformName::new("niri_mask", UniformType::_1i),
                    UniformName::new("geo_to_mask", UniformType::Matrix3x3),
                    UniformName::new("mask_threshold", UniformType::_1f),
                    UniformName::new("mask_softness", UniformType::_1f),
                    UniformName::new("niri_reveal", UniformType::_1f),
                ]),
            )
            .map_err(|err| {
                warn!("error compiling postprocess_clip_and_mask shader: {err:?}");
            })
            .ok();

        let postprocess_clip_and_reveal = renderer
            .compile_custom_texture_shader(
                [
                    include_str!("clipped_surface.frag")
                        .replace("//_DEFINES_", "//_DEFINES_\n#define NIRI_REVEAL"),
                    include_str!("noise.frag").to_owned(),
                    include_str!("rounding_alpha.frag").to_owned(),
                    include_str!("relief.frag").to_owned(),
                    include_str!("postprocess.frag").to_owned(),
                ]
                .concat(),
                &with_light(&[
                    UniformName::new("niri_scale", UniformType::_1f),
                    UniformName::new("geo_size", UniformType::_2f),
                    UniformName::new("corner_radius", UniformType::_4f),
                    UniformName::new("input_to_geo", UniformType::Matrix3x3),
                    UniformName::new("noise", UniformType::_1f),
                    UniformName::new("saturation", UniformType::_1f),
                    UniformName::new("bg_color", UniformType::_4f),
                    UniformName::new("oil_tint", UniformType::_4f),
                    UniformName::new("niri_reveal", UniformType::_1f),
                ]),
            )
            .map_err(|err| {
                warn!("error compiling postprocess_clip_and_reveal shader: {err:?}");
            })
            .ok();

        let mut compile_ground = |defines: &str| {
            renderer
                .compile_custom_texture_shader(
                    [
                        include_str!("ground.frag").replace("//_DEFINES_", defines),
                        include_str!("noise.frag").to_owned(),
                        include_str!("relief.frag").to_owned(),
                    ]
                    .concat(),
                    &with_light(&[
                        UniformName::new("niri_scale", UniformType::_1f),
                        UniformName::new("input_to_geo", UniformType::Matrix3x3),
                        UniformName::new("niri_mask", UniformType::_1i),
                        UniformName::new("geo_to_mask", UniformType::Matrix3x3),
                        UniformName::new("painted", UniformType::_1f),
                        UniformName::new("covered", UniformType::_2f),
                        UniformName::new("niri_flow", UniformType::_1i),
                        UniformName::new("tex_size", UniformType::_2f),
                    ]),
                )
                .map_err(|err| {
                    warn!("error compiling ground shader: {err:?}");
                })
                .ok()
        };
        let ground = compile_ground("//_DEFINES_");
        let ground_out_of_light = compile_ground("//_DEFINES_\n#define NIRI_COVERED");

        let resize = compile_resize_program(renderer, include_str!("resize.frag"))
            .map_err(|err| {
                warn!("error compiling resize shader: {err:?}");
            })
            .ok();

        let gradient_fade = renderer
            .compile_custom_texture_shader(
                include_str!("gradient_fade.frag"),
                &[UniformName::new("cutoff", UniformType::_2f)],
            )
            .map_err(|err| {
                warn!("error compiling gradient fade shader: {err:?}");
            })
            .ok();

        let blur = BlurProgram::compile(renderer)
            .map_err(|err| {
                warn!("error compiling blur shaders: {err:?}");
            })
            .ok();

        let oil = OilProgram::compile(renderer)
            .map_err(|err| {
                warn!("error compiling oil shaders: {err:?}");
            })
            .ok();

        let sketch = SketchProgram::compile(renderer)
            .map_err(|err| {
                warn!("error compiling sketch shaders: {err:?}");
            })
            .ok();

        Self {
            border,
            ink,
            ink_smooth,
            heights,
            shadow,
            clipped_surface,
            clipped_surface_oil_text,
            clipped_surface_header,
            postprocess_and_clip,
            postprocess_clip_and_mask,
            postprocess_clip_and_reveal,
            ground,
            ground_out_of_light,
            resize,
            gradient_fade,
            blur,
            oil,
            sketch,
            custom_resize: RefCell::new(None),
            custom_close: RefCell::new(None),
            custom_open: RefCell::new(None),
        }
    }

    pub fn get_from_frame<'a>(frame: &'a mut GlesFrame<'_, '_>) -> &'a Self {
        let data = frame.egl_context().user_data();
        data.get()
            .expect("shaders::init() must be called when creating the renderer")
    }

    pub fn get(renderer: &mut impl NiriRenderer) -> &Self {
        let renderer = renderer.as_gles_renderer();
        let data = renderer.egl_context().user_data();
        data.get()
            .expect("shaders::init() must be called when creating the renderer")
    }

    pub fn replace_custom_resize_program(
        &self,
        program: Option<ShaderProgram>,
    ) -> Option<ShaderProgram> {
        self.custom_resize.replace(program)
    }

    pub fn replace_custom_close_program(
        &self,
        program: Option<ShaderProgram>,
    ) -> Option<ShaderProgram> {
        self.custom_close.replace(program)
    }

    pub fn replace_custom_open_program(
        &self,
        program: Option<ShaderProgram>,
    ) -> Option<ShaderProgram> {
        self.custom_open.replace(program)
    }

    pub fn program(&self, program: ProgramType) -> Option<ShaderProgram> {
        match program {
            ProgramType::Border => self.border.clone(),
            ProgramType::Ink => self.ink.clone(),
            ProgramType::Shadow => self.shadow.clone(),
            ProgramType::Resize => self
                .custom_resize
                .borrow()
                .clone()
                .or_else(|| self.resize.clone()),
            ProgramType::Close => self.custom_close.borrow().clone(),
            ProgramType::Open => self.custom_open.borrow().clone(),
        }
    }
}

pub fn init(renderer: &mut GlesRenderer) {
    let shaders = Shaders::compile(renderer);
    let data = renderer.egl_context().user_data();
    if !data.insert_if_missing(|| shaders) {
        error!("shaders were already compiled");
    }
}

fn compile_resize_program(
    renderer: &mut GlesRenderer,
    src: &str,
) -> Result<ShaderProgram, GlesError> {
    let mut program = include_str!("resize_prelude.frag").to_string();
    program.push_str(src);
    program.push_str(include_str!("resize_epilogue.frag"));
    program.push_str(include_str!("noise.frag"));
    program.push_str(include_str!("rounding_alpha.frag"));

    ShaderProgram::compile(
        renderer,
        &program,
        &[
            UniformName::new("niri_input_to_curr_geo", UniformType::Matrix3x3),
            UniformName::new("niri_curr_geo_to_prev_geo", UniformType::Matrix3x3),
            UniformName::new("niri_curr_geo_to_next_geo", UniformType::Matrix3x3),
            UniformName::new("niri_curr_geo_size", UniformType::_2f),
            UniformName::new("niri_geo_to_tex_prev", UniformType::Matrix3x3),
            UniformName::new("niri_geo_to_tex_next", UniformType::Matrix3x3),
            UniformName::new("niri_progress", UniformType::_1f),
            UniformName::new("niri_clamped_progress", UniformType::_1f),
            UniformName::new("niri_corner_radius", UniformType::_4f),
            UniformName::new("niri_clip_to_geometry", UniformType::_1f),
        ],
        &["niri_tex_prev", "niri_tex_next"],
    )
}

pub fn set_custom_resize_program(renderer: &mut GlesRenderer, src: Option<&str>) {
    let program = if let Some(src) = src {
        match compile_resize_program(renderer, src) {
            Ok(program) => Some(program),
            Err(err) => {
                warn!("error compiling custom resize shader: {err:?}");
                return;
            }
        }
    } else {
        None
    };

    if let Some(prev) = Shaders::get(renderer).replace_custom_resize_program(program) {
        if let Err(err) = prev.destroy(renderer) {
            warn!("error destroying previous custom resize shader: {err:?}");
        }
    }
}

fn compile_close_program(
    renderer: &mut GlesRenderer,
    src: &str,
) -> Result<ShaderProgram, GlesError> {
    let mut program = include_str!("close_prelude.frag").to_string();
    program.push_str(src);
    program.push_str(include_str!("close_epilogue.frag"));

    ShaderProgram::compile(
        renderer,
        &program,
        &[
            UniformName::new("niri_input_to_geo", UniformType::Matrix3x3),
            UniformName::new("niri_geo_size", UniformType::_2f),
            UniformName::new("niri_geo_to_tex", UniformType::Matrix3x3),
            UniformName::new("niri_progress", UniformType::_1f),
            UniformName::new("niri_clamped_progress", UniformType::_1f),
            UniformName::new("niri_random_seed", UniformType::_1f),
        ],
        &["niri_tex"],
    )
}

pub fn set_custom_close_program(renderer: &mut GlesRenderer, src: Option<&str>) {
    let program = if let Some(src) = src {
        match compile_close_program(renderer, src) {
            Ok(program) => Some(program),
            Err(err) => {
                warn!("error compiling custom close shader: {err:?}");
                return;
            }
        }
    } else {
        None
    };

    if let Some(prev) = Shaders::get(renderer).replace_custom_close_program(program) {
        if let Err(err) = prev.destroy(renderer) {
            warn!("error destroying previous custom close shader: {err:?}");
        }
    }
}

fn compile_open_program(
    renderer: &mut GlesRenderer,
    src: &str,
) -> Result<ShaderProgram, GlesError> {
    let mut program = include_str!("open_prelude.frag").to_string();
    program.push_str(src);
    program.push_str(include_str!("open_epilogue.frag"));

    ShaderProgram::compile(
        renderer,
        &program,
        &[
            UniformName::new("niri_input_to_geo", UniformType::Matrix3x3),
            UniformName::new("niri_geo_size", UniformType::_2f),
            UniformName::new("niri_geo_to_tex", UniformType::Matrix3x3),
            UniformName::new("niri_progress", UniformType::_1f),
            UniformName::new("niri_clamped_progress", UniformType::_1f),
            UniformName::new("niri_random_seed", UniformType::_1f),
        ],
        &["niri_tex"],
    )
}

pub fn set_custom_open_program(renderer: &mut GlesRenderer, src: Option<&str>) {
    let program = if let Some(src) = src {
        match compile_open_program(renderer, src) {
            Ok(program) => Some(program),
            Err(err) => {
                warn!("error compiling custom open shader: {err:?}");
                return;
            }
        }
    } else {
        None
    };

    if let Some(prev) = Shaders::get(renderer).replace_custom_open_program(program) {
        if let Err(err) = prev.destroy(renderer) {
            warn!("error destroying previous custom open shader: {err:?}");
        }
    }
}

pub fn mat3_uniform(name: &str, mat: Mat3) -> Uniform<'_> {
    Uniform::new(
        name,
        UniformValue::Matrix3x3 {
            matrices: vec![mat.to_cols_array()],
            transpose: false,
        },
    )
}

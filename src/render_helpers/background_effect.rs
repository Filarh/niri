use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glam::{Mat3, Vec2};
use niri_config::CornerRadius;
use smithay::backend::allocator::format::has_alpha;
use smithay::backend::renderer::gles::{ffi, GlesError, GlesFrame, GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::{import_surface, RendererSurfaceStateUserData};
use smithay::backend::renderer::{Renderer as _, Texture as _};
use smithay::utils::{Logical, Point, Rectangle, Scale, Transform};
use smithay::wayland::compositor::{with_states, SurfaceData};
use wayland_server::protocol::wl_surface::WlSurface;

use crate::handlers::background_effect::get_cached_blur_region;
use crate::niri_render_elements;
use crate::render_helpers::blur::BlurOptions;
use crate::render_helpers::damage::ExtraDamage;
use crate::render_helpers::effect_buffer::EffectFilter;
use crate::render_helpers::framebuffer_effect::{FramebufferEffect, FramebufferEffectElement};
use crate::render_helpers::oil::{OilOptions, OilThrottle, OilThrottleFrame};
use crate::render_helpers::xray::{XrayElement, XrayPos};
use crate::render_helpers::{oil, pace, RenderCtx};
use crate::utils::region::TransformedRegion;
use crate::utils::surface_geo;

#[derive(Debug)]
pub struct BackgroundEffect {
    nonxray: FramebufferEffect,
    /// Damage when options change.
    damage: ExtraDamage,
    /// Corner radius for clipping.
    ///
    /// Stored here in addition to `RenderParams` to damage when it changes.
    // FIXME: would be good to remove this duplication of radius.
    corner_radius: CornerRadius,
    blur_config: niri_config::Blur,
    oil_config: niri_config::Oil,
    options: Options,
    /// Rate limiting of the non-xray oil recompute.
    oil_throttle: Rc<OilThrottle>,
    /// When the oil effect started painting in.
    reveal_since: Option<Instant>,
    /// Frame when the oil effect was last rendered.
    reveal_last_frame: oil::FrameId,
    /// Area of the effect in the last frame, to tell when a surface suddenly grows.
    reveal_last_area: f64,
    /// Appearance of the oil effect in the last rendered frame.
    last_appearance: EffectAppearance,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Options {
    pub blur: bool,
    pub oil: bool,
    pub oil_strength: Option<f64>,
    pub xray: bool,
    pub noise: Option<f64>,
    pub saturation: Option<f64>,
    pub oil_tint: Option<[f32; 4]>,
}

impl Options {
    fn is_visible(&self) -> bool {
        self.xray
            || self.blur
            || self.oil
            || self.noise.is_some_and(|x| x > 0.)
            || self.saturation.is_some_and(|x| x != 1.)
    }
}

/// A non-xray oil paint effect kept in a render snapshot, e.g. for a closing window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapshotOil {
    pub options: OilOptions,
    pub max_fps: u8,
    pub radius: CornerRadius,
    pub noise: f32,
    pub saturation: f32,
}

/// How much of an effect is shown, for painting it in and out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectAppearance {
    /// How much of the effect is painted in, along brush strokes: 0 is nothing, 1 is everything.
    pub reveal: f32,
    /// Opacity of the effect over the unaffected background.
    pub alpha: f32,
}

impl Default for EffectAppearance {
    fn default() -> Self {
        Self {
            reveal: 1.,
            alpha: 1.,
        }
    }
}

/// Alpha mask for a background effect: the effect only shows where the surface itself is not
/// fully transparent.
#[derive(Debug, Clone)]
pub struct EffectMask {
    /// The surface buffer texture.
    pub texture: GlesTexture,
    /// Maps coordinates normalized to the clip geometry to mask texture coordinates.
    pub geo_to_mask: Mat3,
    /// Mask alpha below which the effect is not shown.
    pub threshold: f32,
}

/// Where a surface's buffer is, for building an [`EffectMask`].
#[derive(Debug, Clone)]
struct MaskSource {
    texture: GlesTexture,
    /// Surface rectangle in the same coordinate space as the effect geometry.
    surface: Rectangle<f64, Logical>,
    /// Source rectangle of the buffer (in buffer-logical coordinates) shown in `surface`.
    src: Rectangle<f64, Logical>,
    /// Size of the buffer in logical coordinates.
    buffer_size: Vec2,
    y_inverted: bool,
}

impl MaskSource {
    fn mask_for(&self, clip: Rectangle<f64, Logical>, threshold: f32) -> EffectMask {
        // Surface-local logical position -> buffer texture coordinates.
        let k = Vec2::new(
            (self.src.size.w / self.surface.size.w) as f32,
            (self.src.size.h / self.surface.size.h) as f32,
        ) / self.buffer_size;
        let c = Vec2::new(self.src.loc.x as f32, self.src.loc.y as f32) / self.buffer_size;

        // Normalized clip geometry coordinates -> surface-local logical position.
        let clip_size = Vec2::new(clip.size.w as f32, clip.size.h as f32);
        let offset = clip.loc - self.surface.loc;
        let offset = Vec2::new(offset.x as f32, offset.y as f32);

        let mut geo_to_mask =
            Mat3::from_translation(offset * k + c) * Mat3::from_scale(clip_size * k);
        if self.y_inverted {
            geo_to_mask = Mat3::from_translation(Vec2::new(0., 1.))
                * Mat3::from_scale(Vec2::new(1., -1.))
                * geo_to_mask;
        }

        EffectMask {
            texture: self.texture.clone(),
            geo_to_mask,
            threshold,
        }
    }
}

/// Binds the mask texture to texture unit 1 for the `postprocess_clip_and_mask` program.
pub fn bind_mask(frame: &mut GlesFrame<'_, '_>, mask: &EffectMask) -> Result<(), GlesError> {
    frame.with_context(|gl| unsafe {
        gl.ActiveTexture(ffi::TEXTURE1);
        gl.BindTexture(ffi::TEXTURE_2D, mask.texture.tex_id());
        gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MIN_FILTER, ffi::LINEAR as i32);
        gl.TexParameteri(ffi::TEXTURE_2D, ffi::TEXTURE_MAG_FILTER, ffi::LINEAR as i32);
        gl.TexParameteri(
            ffi::TEXTURE_2D,
            ffi::TEXTURE_WRAP_S,
            ffi::CLAMP_TO_EDGE as i32,
        );
        gl.TexParameteri(
            ffi::TEXTURE_2D,
            ffi::TEXTURE_WRAP_T,
            ffi::CLAMP_TO_EDGE as i32,
        );
        gl.ActiveTexture(ffi::TEXTURE0);
    })
}

/// Unbinds the mask texture from texture unit 1.
pub fn unbind_mask(frame: &mut GlesFrame<'_, '_>) -> Result<(), GlesError> {
    frame.with_context(|gl| unsafe {
        gl.ActiveTexture(ffi::TEXTURE1);
        gl.BindTexture(ffi::TEXTURE_2D, 0);
        gl.ActiveTexture(ffi::TEXTURE0);
    })
}

/// Render-time parameters.
#[derive(Debug)]
pub struct RenderParams {
    /// Geometry of the background effect.
    pub geometry: Rectangle<f64, Logical>,
    /// Effect subregion, will be clipped to `geometry`.
    ///
    /// `subregion.iter()` should return `geometry`-relative rectangles.
    pub subregion: Option<TransformedRegion>,
    /// Geometry and radius for clipping in the same coordinate space as `geometry`.
    pub clip: Option<(Rectangle<f64, Logical>, CornerRadius)>,
    /// Scale to use for rounding to physical pixels.
    pub scale: f64,
}

impl RenderParams {
    fn fit_clip_radius(&mut self) {
        if let Some((geo, radius)) = &mut self.clip {
            // HACK: increase radius to avoid slight bleed on rounded corners.
            *radius = radius.expanded_by(1.);

            *radius = radius.fit_to(geo.size.w as f32, geo.size.h as f32);
        }
    }
}

niri_render_elements! {
    BackgroundEffectElement => {
        FramebufferEffect = FramebufferEffectElement,
        Xray = XrayElement,
        ExtraDamage = ExtraDamage,
    }
}

impl BackgroundEffect {
    pub fn new() -> Self {
        Self {
            nonxray: FramebufferEffect::new(),
            damage: ExtraDamage::new(),
            corner_radius: CornerRadius::default(),
            blur_config: niri_config::Blur::default(),
            oil_config: niri_config::Oil::default(),
            options: Options::default(),
            oil_throttle: Rc::new(OilThrottle::default()),
            reveal_since: None,
            reveal_last_frame: oil::FrameId::default(),
            reveal_last_area: 0.,
            last_appearance: EffectAppearance::default(),
        }
    }

    /// Damage the background effect, for example when a blur subregion changes.
    pub fn damage(&mut self) {
        self.damage.damage_all();
        self.nonxray.damage();
    }

    pub fn update_config(&mut self, blur_config: niri_config::Blur, oil_config: niri_config::Oil) {
        if self.blur_config == blur_config && self.oil_config == oil_config {
            return;
        }

        self.blur_config = blur_config;
        self.oil_config = oil_config;
        self.damage.damage_all();
        self.nonxray.damage();
    }

    pub fn update_render_elements(
        &mut self,
        corner_radius: CornerRadius,
        effect: niri_config::BackgroundEffect,
        has_blur_region: bool,
    ) {
        // If the surface explicitly requests a blur region, default blur to true.
        let blur = if has_blur_region {
            effect.blur != Some(false)
        } else {
            effect.blur == Some(true)
        };

        let mut options = Options {
            blur,
            oil: effect.oil == Some(true),
            oil_strength: effect.oil_strength,
            xray: effect.xray == Some(true),
            noise: effect.noise,
            saturation: effect.saturation,
            oil_tint: effect.oil_tint,
        };

        // If we have some background effect but xray wasn't explicitly set, default it to true
        // since it's cheaper.
        if options.is_visible() && effect.xray.is_none() {
            options.xray = true;
        }

        if self.options == options && self.corner_radius == corner_radius {
            return;
        }

        self.options = options;
        self.corner_radius = corner_radius;
        self.damage.damage_all();
        self.nonxray.damage();
    }

    pub fn is_visible(&self) -> bool {
        self.options.is_visible()
    }

    /// Computes how much of the oil effect is painted in.
    ///
    /// The effect paints in along brush strokes over `reveal-ms` when it appears, and follows
    /// `reveal_override` (e.g. a window opening animation or the overview progress) if given.
    fn oil_appearance(&mut self, reveal_override: Option<f32>, area: f64) -> EffectAppearance {
        let now = Instant::now();
        let frame = oil::current_frame();

        // Paint in again if the effect missed a frame on its output, i.e. it was hidden, or if
        // the surface suddenly grew a lot, e.g. a pop-up that maps small and then gets its
        // contents, or that swaps its contents for bigger ones.
        let grew = area > self.reveal_last_area * 1.5;
        if self.reveal_since.is_none() || !frame.follows(self.reveal_last_frame) || grew {
            self.reveal_since = Some(now);
        }
        self.reveal_last_frame = frame;
        self.reveal_last_area = area;

        let mut reveal = 1.;
        let duration = Duration::from_millis(u64::from(self.oil_config.reveal_ms));
        if let Some(since) = self.reveal_since {
            if !duration.is_zero() {
                let t = (now - since).as_secs_f32() / duration.as_secs_f32();
                if t < 1. {
                    // Smoothstep, so that the strokes spread over the whole duration.
                    reveal = t * t * (3. - 2. * t);
                    // Keep frames coming until fully painted in.
                    pace::request_frame(now + Duration::from_millis(16));
                }
            }
        }
        if let Some(reveal_override) = reveal_override {
            reveal = f32::min(reveal, reveal_override.clamp(0., 1.));
        }

        let appearance = EffectAppearance { reveal, alpha: 1. };
        if appearance != self.last_appearance {
            self.last_appearance = appearance;
            // This only changes how the painting is shown: redraw it without repainting.
            self.damage.damage_all();
        }
        appearance
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        ctx: RenderCtx<GlesRenderer>,
        ns: Option<usize>,
        mut params: RenderParams,
        xray_pos: XrayPos,
        mask_source: Option<&MaskSource>,
        reveal_override: Option<f32>,
        push: &mut dyn FnMut(BackgroundEffectElement),
    ) {
        if !self.is_visible() {
            return;
        }

        if let Some(clip) = &mut params.clip {
            clip.1 = self.corner_radius;
        }
        params.fit_clip_radius();

        // Oil takes precedence over blur. Surfaces smaller than a brush stroke can't hold a
        // meaningful painting (e.g. the sliver of a hidden dock), so they get no oil.
        let min_size = f64::from(self.oil_config.radius) * 2.;
        let fits_stroke = params.geometry.size.w >= min_size && params.geometry.size.h >= min_size;
        let oil = self.options.oil && !self.oil_config.off && fits_stroke;
        if self.options.oil
            && !fits_stroke
            && !self.options.blur
            && self.options.noise.is_none()
            && self.options.saturation.is_none()
        {
            // Oil was the only requested effect.
            return;
        }
        let area = params.geometry.size.w * params.geometry.size.h;
        let appearance = oil.then(|| self.oil_appearance(reveal_override, area));
        let damage = self.damage.render(params.geometry);

        let blur = self.options.blur && !self.blur_config.off && !oil;
        let oil_options = oil.then(|| {
            let mut options = OilOptions::from(self.oil_config);
            options.stroke = self.options.oil_strength.unwrap_or(1.);
            options
        });
        let blur_options = blur.then_some(BlurOptions::from(self.blur_config));
        let filter = if oil {
            EffectFilter::Oil
        } else if blur {
            EffectFilter::Blur
        } else {
            EffectFilter::None
        };

        // Use noise/saturation from options, falling back to the active filter's defaults, and
        // to no effect if not filtered.
        let (noise, saturation) = match filter {
            EffectFilter::None => (0., 1.),
            EffectFilter::Blur => (self.blur_config.noise, self.blur_config.saturation),
            EffectFilter::Oil => (self.oil_config.noise, self.oil_config.saturation),
        };
        let noise = self.options.noise.unwrap_or(noise) as f32;
        let saturation = self.options.saturation.unwrap_or(saturation) as f32;

        // The oil effect is masked by the surface's own alpha (within the effect region if the
        // surface requested one): it is very visible, so it must not show through the fully
        // transparent parts of a surface (e.g. a hidden dock, a transparent full-screen layer, or
        // the margins around a rounded notification card).
        let mask = if filter == EffectFilter::Oil {
            let clip = params.clip.map_or(params.geometry, |(geo, _)| geo);
            let threshold = self.oil_config.mask_threshold as f32;
            mask_source.map(|source| source.mask_for(clip, threshold))
        } else {
            None
        };

        if self.options.xray {
            let Some(xray) = ctx.xray else {
                return;
            };

            push(damage.into());
            xray.render(
                ctx,
                params,
                xray_pos,
                filter,
                noise,
                saturation,
                mask,
                appearance,
                &mut |elem| push(elem.into()),
            );
        } else {
            // Rate-limit the oil recompute. Once allowed again, damage the effect if a recompute
            // was skipped, so that it catches up even if nothing else changes.
            let oil_throttle = (filter == EffectFilter::Oil).then(|| {
                let physical_area = area * params.scale * params.scale;
                let next_recompute = self
                    .oil_throttle
                    .next_recompute(self.oil_config.max_fps, physical_area);
                if self.oil_throttle.is_pending() {
                    match next_recompute {
                        None => self.nonxray.damage(),
                        // Make sure that a frame happens once we can catch up.
                        Some(next) => pace::request_frame(next),
                    }
                }
                OilThrottleFrame {
                    throttle: self.oil_throttle.clone(),
                    next_recompute,
                    reuse_any_size: false,
                    catch_up: true,
                }
            });

            // In front of the effect, so that it redraws the effect without recapturing it.
            push(damage.into());

            // Render non-xray effect.
            let elem = self.nonxray.render(
                ns,
                params,
                blur_options,
                oil_options,
                noise,
                saturation,
                mask,
                oil_throttle,
                appearance,
            );
            let tint = self.options.oil_tint.filter(|_| oil).unwrap_or_default();
            push(elem.with_tint(tint).into());
        }
    }
}

fn render_params_for_tile(
    geometry: Rectangle<f64, Logical>,
    scale: f64,
    clip_to_geometry: bool,
    block_out: bool,
    blur_region: Option<Arc<Vec<Rectangle<i32, Logical>>>>,
    surface_geo: Rectangle<f64, Logical>,
    surface_anim_scale: Scale<f64>,
) -> Option<RenderParams> {
    // Effects not requested by the surface itself are drawn to match the geometry.
    let mut clip = true;

    let mut effect_geometry = geometry;
    let mut subregion = None;
    if let Some(rects) = blur_region {
        if rects.is_empty() {
            // Surface has a set, but empty blur region.
            return None;
        } else {
            // If the surface itself requests the effects, apply different defaults.
            clip = clip_to_geometry;

            // Use geometry-shaped blur for blocked-out windows to avoid unintentionally
            // leaking any surface shapes. We render those windows as geometry-shaped solid
            // rectangles anyway.
            if block_out {
                clip = true;
            } else {
                let mut surface_geo = surface_geo.upscale(surface_anim_scale);
                surface_geo.loc += geometry.loc;

                subregion = Some(TransformedRegion {
                    rects,
                    scale: surface_anim_scale,
                    offset: surface_geo.loc,
                });

                surface_geo = surface_geo
                    .to_physical_precise_round(scale)
                    .to_logical(scale);
                effect_geometry = surface_geo;
            }
        }
    }

    // This corner radius is reset to self.corner_radius in render().
    let clip = clip.then_some((geometry, CornerRadius::default()));

    Some(RenderParams {
        geometry: effect_geometry,
        subregion,
        clip,
        scale,
    })
}

/// Finds the buffer of a surface for masking a background effect by its alpha.
///
/// `surface_geo` is relative to `origin` and gets scaled by `surface_anim_scale`.
fn mask_source(
    renderer: &mut GlesRenderer,
    states: &SurfaceData,
    origin: Point<f64, Logical>,
    surface_geo: Rectangle<f64, Logical>,
    surface_anim_scale: Scale<f64>,
) -> Option<MaskSource> {
    // Surfaces are imported for the renderer that draws them. On a TTY that's a multi-GPU renderer,
    // whose textures are of a different type, so make sure that there's a GLES texture too.
    if let Err(err) = import_surface(renderer, states) {
        warn!("error importing surface for a mask: {err:?}");
        return None;
    }

    let data = states.data_map.get::<RendererSurfaceStateUserData>()?;
    let data = data.lock().unwrap();

    // Only plain RGBA buffers can be sampled as a mask.
    if data.buffer_transform() != Transform::Normal {
        return None;
    }
    let texture = data.texture::<GlesTexture>(renderer.context_id())?;
    if !texture.format().is_some_and(has_alpha) {
        return None;
    }

    let view = data.view()?;
    let buffer_size = data.buffer_size()?;
    if view.dst.w <= 0 || view.dst.h <= 0 || buffer_size.w <= 0 || buffer_size.h <= 0 {
        return None;
    }

    let mut surface = surface_geo.upscale(surface_anim_scale);
    surface.loc += origin;

    Some(MaskSource {
        texture: texture.clone(),
        surface,
        src: view.src,
        buffer_size: Vec2::new(buffer_size.w as f32, buffer_size.h as f32),
        y_inverted: texture.is_y_inverted(),
    })
}

/// A header drawn by a client in a surface of its own, above the main surface.
#[derive(Debug, Clone)]
pub struct Header {
    /// Contents of the main surface.
    pub content: EffectMask,
    /// Height of the header in logical pixels.
    pub height: f64,
}

impl Header {
    /// Finds the header of a window with the given main surface.
    ///
    /// `surface_off` is the offset of the main surface from `geometry`.
    pub fn find(
        renderer: &mut GlesRenderer,
        geometry: Rectangle<f64, Logical>,
        surface: &WlSurface,
        surface_off: Point<f64, Logical>,
    ) -> Option<Self> {
        // The window extends above its main surface only when there's something else there.
        if surface_off.y <= 0. {
            return None;
        }

        with_states(surface, |states| {
            let size = {
                let data = states.data_map.get::<RendererSurfaceStateUserData>()?;
                let view = data.lock().unwrap().view()?;
                view.dst.to_f64()
            };
            let surface_geo = Rectangle::new(surface_off, size);
            let source = mask_source(renderer, states, geometry.loc, surface_geo, Scale::from(1.))?;
            Some(Self {
                content: source.mask_for(geometry, 0.),
                height: surface_off.y,
            })
        })
    }

    /// Whether an element is the header, rather than some other part of the window.
    pub fn is(&self, elem: Rectangle<f64, Logical>, window: Rectangle<f64, Logical>) -> bool {
        let bottom = elem.loc.y + elem.size.h - window.loc.y;
        (bottom - self.height).abs() <= 1. && elem.size.w >= window.size.w * 0.9
    }
}

/// Per-surface background effect stored in its data map.
struct SurfaceBackgroundEffect(Mutex<BackgroundEffect>);

impl SurfaceBackgroundEffect {
    fn get(states: &SurfaceData) -> &Self {
        states
            .data_map
            .get_or_insert(|| SurfaceBackgroundEffect(Mutex::new(BackgroundEffect::new())))
    }
}

pub fn damage_surface(states: &SurfaceData) {
    if let Some(effect) = states.data_map.get::<SurfaceBackgroundEffect>() {
        effect.0.lock().unwrap().damage();
    }
}

// Silence, Clippy
// A Smithay user is talking
#[allow(clippy::too_many_arguments)]
pub fn render_for_tile(
    ctx: RenderCtx<GlesRenderer>,
    ns: Option<usize>,
    geometry: Rectangle<f64, Logical>,
    scale: f64,
    clip_to_geometry: bool,
    surface: &WlSurface,
    surface_off: Point<f64, Logical>,
    surface_anim_scale: Scale<f64>,
    blur_config: niri_config::Blur,
    oil_config: niri_config::Oil,
    radius: CornerRadius,
    effect: niri_config::BackgroundEffect,
    should_block_out: bool,
    xray_pos: XrayPos,
    reveal_override: Option<f32>,
    push: &mut dyn FnMut(BackgroundEffectElement),
) {
    with_states(surface, |states| {
        let background_effect = SurfaceBackgroundEffect::get(states);
        let mut background_effect = background_effect.0.lock().unwrap();

        let blur_region = get_cached_blur_region(states);
        let has_blur_region = blur_region.as_ref().is_some_and(|r| !r.is_empty());

        background_effect.update_config(blur_config, oil_config);
        background_effect.update_render_elements(radius, effect, has_blur_region);

        if !background_effect.is_visible() {
            return;
        }

        let mut surface_geo = surface_geo(states).unwrap_or_default().to_f64();
        surface_geo.loc += surface_off;

        let Some(params) = render_params_for_tile(
            geometry,
            scale,
            clip_to_geometry,
            should_block_out,
            blur_region,
            surface_geo,
            surface_anim_scale,
        ) else {
            return;
        };

        let mask_source = mask_source(
            ctx.renderer,
            states,
            geometry.loc,
            surface_geo,
            surface_anim_scale,
        );

        let xray_pos = xray_pos.offset(params.geometry.loc - geometry.loc);
        background_effect.render(
            ctx,
            ns,
            params,
            xray_pos,
            mask_source.as_ref(),
            reveal_override,
            push,
        );
    });
}

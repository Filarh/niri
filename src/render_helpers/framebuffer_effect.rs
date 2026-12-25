use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glam::{Mat3, Vec2};
use niri_config::CornerRadius;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::{Element, Id, RenderElement};
use smithay::backend::renderer::gles::{
    ffi, GlesError, GlesFrame, GlesRenderer, GlesTexture, Uniform,
};
use smithay::backend::renderer::utils::CommitCounter;
use smithay::backend::renderer::{
    ContextId, Frame as _, FrameContext, Offscreen, Renderer as _, Texture as _,
};
use smithay::gpu_span_location;
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Logical, Physical, Rectangle, Scale, Size, Transform};

use crate::backend::tty::{TtyFrame, TtyRenderer, TtyRendererError};
use crate::render_helpers::background_effect::{
    bind_beside, bind_mask, unbind_mask, EffectAppearance, EffectMask, RenderParams,
};
use crate::render_helpers::behind::{self, Scene};
use crate::render_helpers::blur::{Blur, BlurOptions};
use crate::render_helpers::light::{self, parts, InFront, Material};
use crate::render_helpers::oil::{Oil, OilOptions, OilThrottleFrame};
use crate::render_helpers::renderer::AsGlesFrame as _;
use crate::render_helpers::shaders::{mat3_uniform, Shaders};
use crate::utils::region::TransformedRegion;

#[derive(Debug)]
pub struct FramebufferEffect {
    id: Id,
    commit: CommitCounter,
    /// Storage that outlives the element, see [`Self::new_persistent()`].
    persistent: Option<Rc<RefCell<Option<Inner>>>>,
}

#[derive(Debug)]
pub struct FramebufferEffectElement {
    id: Id,
    commit: CommitCounter,
    geometry: Rectangle<f64, Logical>,
    clip_geo: Rectangle<f64, Logical>,
    corner_radius: CornerRadius,
    subregion: Option<TransformedRegion>,
    scale: f32,
    persistent: Option<Rc<RefCell<Option<Inner>>>>,
    blur_options: Option<BlurOptions>,
    oil_options: Option<OilOptions>,
    noise: f32,
    saturation: f32,
    mask: Option<EffectMask>,
    oil_throttle: Option<OilThrottleFrame>,
    /// If set, the effect is painted in along brush strokes and blended with this opacity.
    appearance: Option<EffectAppearance>,
    /// Color (unpremultiplied) that the effect is mixed towards by its alpha.
    tint: [f32; 4],
    /// Effects that this must not be lit behind.
    in_front: InFront,
}

#[derive(Debug)]
struct Inner {
    framebuffer: Option<GlesTexture>,
    blur: Option<Blur>,
    oil: Option<Oil>,
    intermediate: Option<GlesTexture>,
    /// Whether `intermediate` was last shown scaled to a different size, e.g. while the overview
    /// zooms.
    intermediate_scaled: bool,
    /// What `intermediate` was computed from.
    painted: Option<Painted>,
    /// The previous result fading out after a recompute replaced a scaled one, and when the fade
    /// started, so that the switch to the fresh result isn't a visible jump.
    fading_out: Option<(GlesTexture, Instant)>,
    /// Reusable storage for subregion-filtered damage rects.
    subregion_damage: Vec<Rectangle<i32, Physical>>,
}

/// Everything that the result of an effect depends on.
#[derive(Debug, PartialEq)]
struct Painted {
    behind: Scene,
    dst: Rectangle<i32, Physical>,
    size: Size<i32, Buffer>,
    blur_options: Option<BlurOptions>,
    oil_options: Option<OilOptions>,
}

impl FramebufferEffect {
    pub fn new() -> Self {
        Self {
            id: Id::new(),
            commit: CommitCounter::default(),
            persistent: None,
        }
    }

    /// Creates an effect whose result is kept while its element isn't rendered, e.g. while the
    /// overview is closed, rather than in the damage tracker's cache, which drops it.
    pub fn new_persistent() -> Self {
        Self {
            persistent: Some(Rc::new(RefCell::new(None))),
            ..Self::new()
        }
    }

    pub fn damage(&mut self) {
        self.commit.increment();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &self,
        ns: Option<usize>,
        params: RenderParams,
        blur_options: Option<BlurOptions>,
        oil_options: Option<OilOptions>,
        noise: f32,
        saturation: f32,
        mask: Option<EffectMask>,
        oil_throttle: Option<OilThrottleFrame>,
        appearance: Option<EffectAppearance>,
    ) -> FramebufferEffectElement {
        let (clip_geo, corner_radius) = params
            .clip
            .unwrap_or((params.geometry, CornerRadius::default()));

        let mut id = self.id.clone();
        if let Some(ns) = ns {
            id = id.namespaced(ns);
        }

        FramebufferEffectElement {
            id,
            commit: self.commit,
            geometry: params.geometry,
            clip_geo,
            corner_radius,
            subregion: params.subregion,
            scale: params.scale as f32,
            persistent: self.persistent.clone(),
            blur_options,
            oil_options,
            noise,
            saturation,
            mask,
            oil_throttle,
            appearance,
            tint: [0.; 4],
            in_front: InFront::now(),
        }
    }
}

impl FramebufferEffectElement {
    /// Mixes the effect towards `tint` (unpremultiplied) by its alpha.
    pub fn with_tint(mut self, tint: [f32; 4]) -> Self {
        self.tint = tint;
        self
    }

    /// Maps texture coordinates within `crop` to those within `clip_geo`.
    fn input_to_clip_geo(&self, crop: Rectangle<f64, Logical>, frame: &GlesFrame<'_, '_>) -> Mat3 {
        let transform = frame.transformation();
        let offset = crop.loc - (self.clip_geo.loc - self.geometry.loc);
        let offset = Vec2::new(offset.x as f32, offset.y as f32);
        let crop_size = Vec2::new(crop.size.w as f32, crop.size.h as f32);
        let clip_size = Vec2::new(self.clip_geo.size.w as f32, self.clip_geo.size.h as f32);

        // Our v_coords are [0, 1] inside crop. We want them to be [0, 1] inside clip_geo.
        let input_to_clip_geo =
            Mat3::from_scale(crop_size / clip_size) * Mat3::from_translation(offset / crop_size);

        // Revert the effect of the texture transform.
        let transform_mat = Mat3::from_translation(Vec2::new(0.5, 0.5))
            * Mat3::from_cols_array(transform.matrix().as_ref())
            * Mat3::from_translation(Vec2::new(-0.5, -0.5));
        input_to_clip_geo * transform_mat
    }

    fn compute_uniforms(
        &self,
        crop: Rectangle<f64, Logical>,
        frame: &GlesFrame<'_, '_>,
        lit: bool,
    ) -> Vec<Uniform<'static>> {
        let clip_geo_size = (self.clip_geo.size.w as f32, self.clip_geo.size.h as f32);

        let mut uniforms = vec![
            Uniform::new("niri_scale", self.scale),
            Uniform::new("geo_size", clip_geo_size),
            Uniform::new("corner_radius", <[f32; 4]>::from(self.corner_radius)),
            mat3_uniform("input_to_geo", self.input_to_clip_geo(crop, frame)),
            Uniform::new("noise", self.noise),
            Uniform::new("saturation", self.saturation),
            Uniform::new("bg_color", [0f32, 0., 0., 0.]),
            Uniform::new("oil_tint", self.tint),
        ];
        uniforms.extend(light::uniforms(frame, lit.then_some(Material::Oil)));
        uniforms
    }
}

impl Element for FramebufferEffectElement {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.commit
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        // We don't use src for drawing but we can use it to figure out how we were cropped.
        let size = self.geometry.size.to_buffer(1., Transform::Normal);
        Rectangle::from_size(size)
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.geometry.to_physical_precise_round(scale)
    }

    fn is_framebuffer_effect(&self) -> bool {
        true
    }
}

impl RenderElement<GlesRenderer> for FramebufferEffectElement {
    fn capture_framebuffer(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        cache: &UserDataMap,
    ) -> Result<(), GlesError> {
        let _span = tracy_client::span!("FramebufferEffectElement::capture_framebuffer");
        let location = gpu_span_location!("FramebufferEffectElement::capture_framebuffer");
        frame.with_gpu_span(location, |frame| {
            let output_rect = Rectangle::from_size(frame.output_size());
            let transform = frame.transformation();

            let mut guard = frame.renderer();

            let mut persistent_guard;
            let mut cache_guard;
            let inner: &mut Inner = if let Some(persistent) = &self.persistent {
                persistent_guard = persistent.borrow_mut();
                let renderer = guard.as_mut();
                let context_id = renderer.context_id();
                if persistent_guard
                    .as_ref()
                    .is_some_and(|inner| !inner.is_for(&context_id))
                {
                    *persistent_guard = None;
                }
                persistent_guard.get_or_insert_with(|| Inner::new(renderer))
            } else {
                let cell = cache.get_or_insert::<RefCell<Inner>, _>(|| {
                    RefCell::new(Inner::new(guard.as_mut()))
                });
                cache_guard = cell.borrow_mut();
                &mut cache_guard
            };

            // We want clamp-to-edge behavior for out-of-bounds pixels. However, glBlitFramebuffer
            // seems to skip out-of-bounds pixels, even though my reading of the docs suggests
            // otherwise (we use GL_LINEAR filter). So, clamp dst to the framebuffer bounds
            // ourselves.
            let clamped_dst = match dst.intersection(output_rect) {
                Some(clamped) => clamped,
                None => {
                    inner.intermediate = None;
                    return Ok(());
                }
            };
            let clamp_scale = clamped_dst.size.to_f64() / dst.size.to_f64();

            let dst = transform.transform_rect_in(clamped_dst, &output_rect.size);

            // Compute size from our geometry and scale.
            //
            // The "correct" size is always dst.size since that's the pixel region we're actually
            // blitting. However, using dst.size causes two undesirable things when zooming out for
            // the overview:
            // 1. dst.size shrinks every frame, causing a texture realloaction for every fb effect
            //    element every frame.
            // 2. The underlying blur visually expands. This is technically correct, since the
            //    underlying contents shrink, but it's not what you visually expect: you expect the
            //    blur to also shrink as the windows zoom out, to give the zooming out effect.
            //
            // Using size computed from geometry and scale solves both of those problems (even
            // though there's a bit of a cost in that zoomed-out elements still blur the entire
            // unzoomed texture size, and even though the blur ends up slightly wrong as there's two
            // layers of texture resampling, up and back down).
            //
            // Here we use src.size rather than geometry directly because src takes into account
            // cropping.
            let size = src
                .size
                .to_logical(1., Transform::Normal)
                .upscale(clamp_scale)
                .to_physical_precise_round(self.scale);
            let size = transform.transform_size(size);

            let size = size.to_logical(1).to_buffer(1, Transform::Normal);

            // Keep the previous result if it would come out the same.
            let painted = behind::take(&self.id).map(|behind| Painted {
                behind,
                dst,
                size,
                blur_options: self.blur_options,
                oil_options: self.oil_options,
            });
            if painted.is_some()
                && painted == inner.painted
                && inner.intermediate.is_some()
                && !inner.intermediate_scaled
            {
                if let Some(throttle) = &self.oil_throttle {
                    throttle.throttle.up_to_date();
                }
                return Ok(());
            }

            // If the oil recompute is throttled, keep showing the previous result, as long as it
            // still fits.
            if let Some(throttle) = &self.oil_throttle {
                let previous_fits = inner
                    .intermediate
                    .as_ref()
                    .is_some_and(|t| throttle.reuse_any_size || t.size() == size);
                if let (Some(next), true) = (throttle.next_recompute, previous_fits) {
                    if throttle.catch_up {
                        throttle.throttle.skipped(next);
                    }
                    if inner
                        .intermediate
                        .as_ref()
                        .is_some_and(|t| t.size() != size)
                    {
                        inner.intermediate_scaled = true;
                    }
                    return Ok(());
                }
            }
            inner.painted = None;

            // Crossfade from a result that was shown scaled into the fresh one.
            let previous = inner.intermediate.take();
            if std::mem::take(&mut inner.intermediate_scaled) && self.oil_options.is_some() {
                inner.fading_out = previous.map(|t| (t, Instant::now()));
            } else {
                // Let go of the previous result, so that its texture can be reused.
                drop(previous);
            }

            // Recreate framebuffer if needed.
            if inner
                .framebuffer
                .as_ref()
                .is_some_and(|fb| fb.size() != size)
            {
                inner.framebuffer = None;
            }
            let framebuffer = if let Some(fb) = &inner.framebuffer {
                fb
            } else {
                trace!("creating framebuffer texture sized {} × {}", size.w, size.h);
                let renderer = guard.as_mut();
                let texture = renderer.create_buffer(Fourcc::Abgr8888, size)?;
                inner.framebuffer.insert(texture)
            };

            // Prepare oil textures. Oil takes precedence over blur.
            let mut oil = Option::zip(inner.oil.as_mut(), self.oil_options);
            if let Some((o, _)) = &mut oil {
                let renderer = guard.as_mut();
                if let Err(err) = o.prepare_textures(
                    |fourcc, size| renderer.create_buffer(fourcc, size),
                    framebuffer,
                ) {
                    warn!("error preparing oil textures: {err:?}");
                    oil = None;
                }
            }

            // Prepare blur textures.
            let blur_options = self.blur_options.filter(|_| self.oil_options.is_none());
            let mut blur = Option::zip(inner.blur.as_mut(), blur_options);
            if let Some((b, options)) = &mut blur {
                let renderer = guard.as_mut();
                if let Err(err) = b.prepare_textures(
                    |fourcc, size| renderer.create_buffer(fourcc, size),
                    framebuffer,
                    *options,
                ) {
                    warn!("error preparing blur textures: {err:?}");
                    blur = None;
                }
            }

            // We can't use renderer.with_context() as that will reset the GlesFrame binding that we
            // want to blit from.
            drop(guard);

            // Blit the framebuffer contents.
            frame.with_context(|gl| unsafe {
                while gl.GetError() != ffi::NO_ERROR {}

                let mut current_fbo = 0i32;
                gl.GetIntegerv(ffi::DRAW_FRAMEBUFFER_BINDING, &mut current_fbo as *mut _);

                // BlitFramebuffer is affected by the scissor test, we don't want that.
                gl.Disable(ffi::SCISSOR_TEST);

                let mut fbo = 0;
                gl.GenFramebuffers(1, &mut fbo as *mut _);
                gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, fbo);

                gl.FramebufferTexture2D(
                    ffi::DRAW_FRAMEBUFFER,
                    ffi::COLOR_ATTACHMENT0,
                    ffi::TEXTURE_2D,
                    framebuffer.tex_id(),
                    0,
                );

                gl.BlitFramebuffer(
                    dst.loc.x,
                    dst.loc.y,
                    dst.loc.x + dst.size.w,
                    dst.loc.y + dst.size.h,
                    0,
                    0,
                    size.w,
                    size.h,
                    ffi::COLOR_BUFFER_BIT,
                    ffi::LINEAR,
                );

                // Restore state set by GlesFrame that we just modified.
                gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, current_fbo as u32);
                gl.Enable(ffi::SCISSOR_TEST);

                gl.DeleteFramebuffers(1, &mut fbo as *mut _);

                if gl.GetError() != ffi::NO_ERROR {
                    Err(GlesError::BlitError)
                } else {
                    Ok(())
                }
            })??;

            // If no filter is on, use the unfiltered texture.
            if self.oil_options.is_none() && self.blur_options.is_none() {
                inner.intermediate = Some(framebuffer.clone());
                inner.painted = painted;
                return Ok(());
            }

            if let Some((oil, options)) = oil {
                let mut guard = frame.renderer();
                let renderer = guard.as_mut();
                match oil.render(renderer, framebuffer, options) {
                    Ok(oiled) => {
                        inner.intermediate = Some(oiled);
                        if let Some(throttle) = &self.oil_throttle {
                            throttle.throttle.recomputed();
                        }
                    }
                    Err(err) => {
                        warn!("error rendering oil: {err:?}");
                    }
                }
            } else if let Some((blur, options)) = blur {
                let mut guard = frame.renderer();
                let renderer = guard.as_mut();
                match blur.render(renderer, framebuffer, options) {
                    Ok(blurred) => inner.intermediate = Some(blurred),
                    Err(err) => {
                        warn!("error rendering blur: {err:?}");
                    }
                }
            }

            if inner.intermediate.is_some() {
                inner.painted = painted;
            }

            Ok(())
        })
    }

    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        _opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        let mut persistent_guard;
        let mut cache_guard;
        let inner: &mut Inner = if let Some(persistent) = &self.persistent {
            persistent_guard = persistent.borrow_mut();
            let Some(inner) = persistent_guard.as_mut() else {
                return Ok(());
            };
            inner
        } else {
            let Some(cache) = cache else {
                return Ok(());
            };
            let Some(cell) = cache.get::<RefCell<Inner>>() else {
                return Ok(());
            };
            cache_guard = cell.borrow_mut();
            &mut cache_guard
        };

        let Some(texture) = inner.intermediate.clone() else {
            return Ok(());
        };
        let fading_out = match inner.fading_out.take() {
            Some((t, start)) if start.elapsed() < CROSSFADE => {
                inner.fading_out = Some((t.clone(), start));
                Some((t, start))
            }
            _ => None,
        };

        // Clamp the same way as in capture_framebuffer().
        let output_rect = Rectangle::from_size(frame.output_size());
        let clamped_dst = match dst.intersection(output_rect) {
            Some(clamped) => clamped,
            None => return Ok(()),
        };
        let clamp_offset = clamped_dst.loc - dst.loc;
        let visible = Rectangle::new(clamp_offset, clamped_dst.size);
        let clamp_damage = |rect: &Rectangle<i32, Physical>| {
            let mut rect = rect.intersection(visible)?;
            rect.loc -= clamp_offset;
            Some(rect)
        };
        let ground = inner.framebuffer.clone();
        let flow = inner.oil.as_ref().and_then(Oil::flow).cloned();

        // Filter damage by subregion, reusing the stored Vec to avoid allocation.
        let filtered = &mut inner.subregion_damage;
        filtered.clear();

        if let Some(subregion) = &self.subregion {
            // Convert to subregion coordinates.
            let mut crop = src.to_logical(1., Transform::Normal, &src.size);
            crop.loc += self.geometry.loc;
            subregion.filter_damage(crop, dst, damage, filtered);
        } else {
            filtered.extend(damage.iter());
        };

        let painted: Vec<_> = filtered.iter().filter_map(clamp_damage).collect();
        drop(inner);

        // Adjust src proportionally to the dst clamping.
        let src_loc = src.loc.to_logical(1., Transform::Normal, &src.size);
        let dst_to_src = src.size / dst.size.to_f64();
        let crop = Rectangle::new(
            src_loc + clamp_offset.to_f64().upscale(dst_to_src).to_logical(1.),
            clamped_dst.size.to_f64().upscale(dst_to_src).to_logical(1.),
        );

        if let Some(ground) = ground {
            let damage: Vec<_> = damage.iter().filter_map(clamp_damage).collect();
            self.draw_ground(frame, &ground, flow.as_ref(), crop, clamped_dst, &damage)?;
        }
        if painted.is_empty() {
            return Ok(());
        }

        let alpha = self.appearance.map_or(1., |a| a.alpha);
        self.draw_texture(frame, &texture, crop, clamped_dst, &painted, alpha)?;

        if let Some((previous, start)) = fading_out {
            let t = (start.elapsed().as_secs_f32() / CROSSFADE.as_secs_f32()).min(1.);
            let fade = 1. - t * t * (3. - 2. * t);
            self.draw_texture(frame, &previous, crop, clamped_dst, &painted, alpha * fade)?;
        }

        Ok(())
    }
}

/// Duration of the crossfade from a scaled result into a recomputed one. Owners of effects that
/// get reused scaled should keep damaging them for a while after they stop, so that the crossfade
/// gets drawn.
pub const CROSSFADE: Duration = Duration::from_millis(150);

impl FramebufferEffectElement {
    /// Draws the picture around what's painted: what's behind an effect is left unlit for its copy,
    /// so all of it that still shows gets its light here, and the paint its soft edge.
    fn draw_ground(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        texture: &GlesTexture,
        flow: Option<&GlesTexture>,
        crop: Rectangle<f64, Logical>,
        clamped_dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        // Without a mask, everything is painted.
        let Some(mask) = &self.mask else {
            return Ok(());
        };
        let shaders = Shaders::get_from_frame(frame);
        let program = if light::reaches(clamped_dst) {
            &shaders.ground
        } else {
            &shaders.ground_out_of_light
        };
        let Some(program) = program.clone() else {
            return Ok(());
        };
        let (alpha, reveal) = self.appearance.map_or((1., 1.), |a| (a.alpha, a.reveal));
        let size = texture.size();
        let painted = if mask.sketched && flow.is_some() {
            reveal
        } else {
            0.
        };
        // Paint that's fully there is opaque. The shader looks around by a logical pixel at most.
        let is_whole = painted == 1. && alpha == 1.;
        let is_zoomed_out = f64::from(clamped_dst.size.w) < crop.size.w.floor()
            || f64::from(clamped_dst.size.h) < crop.size.h.floor();
        let covered = if is_whole && !is_zoomed_out {
            let mask = mask.texture.size().to_f64();
            [0.5 / mask.w as f32, 0.5 / mask.h as f32]
        } else {
            [0.; 2]
        };

        let split = self.in_front.split_damage(clamped_dst, damage);
        for (lit, damage) in parts(&split, damage) {
            let lit = lit && light::is_lit();
            if !lit && painted == 0. {
                continue;
            }

            let mut uniforms = vec![
                Uniform::new("niri_scale", self.scale),
                mat3_uniform("input_to_geo", self.input_to_clip_geo(crop, frame)),
                Uniform::new("niri_mask", 1i32),
                mat3_uniform("geo_to_mask", mask.geo_to_mask),
                Uniform::new("painted", painted),
                Uniform::new("covered", covered),
                Uniform::new("niri_flow", 2i32),
                Uniform::new("tex_size", (size.w as f32, size.h as f32)),
            ];
            uniforms.extend(light::uniforms(frame, lit.then_some(Material::Surface)));

            bind_mask(frame, mask)?;
            bind_beside(frame, 2, flow)?;
            let res = frame.render_texture_from_to(
                texture,
                Rectangle::from_size(size.to_f64()),
                clamped_dst,
                damage,
                &[],
                // The copy has the same transform as the frame.
                frame.transformation().invert(),
                alpha,
                Some(&program),
                &uniforms,
            );
            bind_beside(frame, 2, None)?;
            unbind_mask(frame)?;
            res?;
        }
        Ok(())
    }

    fn draw_texture(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        texture: &GlesTexture,
        crop: Rectangle<f64, Logical>,
        clamped_dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        alpha: f32,
    ) -> Result<(), GlesError> {
        let split = self.in_front.split_damage(clamped_dst, damage);
        for (lit, damage) in parts(&split, damage) {
            self.draw_texture_part(frame, texture, crop, clamped_dst, damage, alpha, lit)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_texture_part(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        texture: &GlesTexture,
        crop: Rectangle<f64, Logical>,
        clamped_dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        alpha: f32,
        lit: bool,
    ) -> Result<(), GlesError> {
        let reveal = self.appearance.map_or(1., |a| a.reveal);

        if let Some(mask) = &self.mask {
            let program = Shaders::get_from_frame(frame)
                .postprocess_clip_and_mask
                .clone();
            let Some(program) = program else {
                // Without the mask shader, draw nothing rather than paint over transparent
                // parts of the surface.
                return Ok(());
            };

            let mut uniforms = self.compute_uniforms(crop, frame, lit);
            uniforms.extend(mask.uniforms(reveal));

            bind_mask(frame, mask)?;
            let res = frame.render_texture_from_to(
                texture,
                Rectangle::from_size(texture.size().to_f64()),
                clamped_dst,
                damage,
                &[],
                // The intermediate texture has the same transform as the frame.
                frame.transformation().invert(),
                alpha,
                Some(&program),
                &uniforms,
            );
            unbind_mask(frame)?;
            return res;
        }

        if self.appearance.is_some() {
            let program = Shaders::get_from_frame(frame)
                .postprocess_clip_and_reveal
                .clone();
            if let Some(program) = program {
                let mut uniforms = self.compute_uniforms(crop, frame, lit);
                uniforms.extend([Uniform::new("niri_reveal", reveal)]);
                return frame.render_texture_from_to(
                    texture,
                    Rectangle::from_size(texture.size().to_f64()),
                    clamped_dst,
                    damage,
                    &[],
                    // The intermediate texture has the same transform as the frame.
                    frame.transformation().invert(),
                    alpha,
                    Some(&program),
                    &uniforms,
                );
            }
        }

        let program = Shaders::get_from_frame(frame).postprocess_and_clip.clone();
        let uniforms = program
            .is_some()
            .then(|| self.compute_uniforms(crop, frame, lit));
        let uniforms = uniforms.as_ref().map_or(&[][..], |x| &x[..]);

        frame.render_texture_from_to(
            texture,
            Rectangle::from_size(texture.size().to_f64()),
            clamped_dst,
            damage,
            &[],
            // The intermediate texture has the same transform as the frame.
            frame.transformation().invert(),
            alpha,
            program.as_ref(),
            uniforms,
        )
    }
}

impl<'render> RenderElement<TtyRenderer<'render>> for FramebufferEffectElement {
    fn capture_framebuffer(
        &self,
        frame: &mut TtyFrame<'_, '_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        cache: &UserDataMap,
    ) -> Result<(), TtyRendererError<'render>> {
        let gles_frame = frame.as_gles_frame();
        RenderElement::<GlesRenderer>::capture_framebuffer(&self, gles_frame, src, dst, cache)?;
        Ok(())
    }

    fn draw(
        &self,
        frame: &mut TtyFrame<'_, '_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), TtyRendererError<'render>> {
        let gles_frame = frame.as_gles_frame();
        RenderElement::<GlesRenderer>::draw(
            &self,
            gles_frame,
            src,
            dst,
            damage,
            opaque_regions,
            cache,
        )?;
        Ok(())
    }
}

impl Inner {
    /// Whether this was created for the renderer with `context_id`.
    fn is_for(&self, context_id: &ContextId<GlesTexture>) -> bool {
        self.oil
            .as_ref()
            .is_none_or(|oil| oil.context_id() == *context_id)
    }

    fn new(renderer: &mut GlesRenderer) -> Self {
        Inner {
            framebuffer: None,
            blur: Blur::new(renderer),
            oil: Oil::new(renderer),
            intermediate: None,
            intermediate_scaled: false,
            painted: None,
            fading_out: None,
            subregion_damage: Vec::new(),
        }
    }
}

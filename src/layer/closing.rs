//! Closing animation for layer-shell surfaces and their pop-ups with the oil paint effect.
//!
//! niri has no layer-shell closing animations, so when a surface with the oil paint background
//! effect goes away, its oil would vanish at once. Instead, a snapshot of the surface's last frame
//! is kept for `reveal-ms`: the snapshot fades out, while the oil underneath it (masked by the
//! snapshot's own alpha, like for the live surface) dissolves along brush strokes.
//!
//! Snapshots are only taken for surfaces that have the oil effect, when they close.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use glam::Mat3;
use niri_config::CornerRadius;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point, Rectangle, Scale, Transform};

use crate::render_helpers::background_effect::{EffectAppearance, EffectMask, RenderParams};
use crate::render_helpers::framebuffer_effect::{FramebufferEffect, FramebufferEffectElement};
use crate::render_helpers::oil::{OilOptions, OilThrottle, OilThrottleFrame};
use crate::render_helpers::pace;
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::render_to_encompassing_texture;
use crate::render_helpers::sketch::{Contents, Look, Sketch};
use crate::render_helpers::surface::push_elements_from_surface_tree;
use crate::render_helpers::texture::{TextureBuffer, TextureRenderElement};

/// The oil paint effect of a closing surface.
#[derive(Debug, Clone, Copy)]
pub struct ClosingOil {
    pub options: OilOptions,
    pub radius: CornerRadius,
    pub noise: f32,
    pub saturation: f32,
    pub mask_threshold: f32,
    /// How the oil was sketched around the surface, if it was.
    pub look: Option<Look>,
}

#[derive(Debug)]
pub struct ClosingSurface {
    /// Last frame of the surface.
    buffer: TextureBuffer<GlesTexture>,
    /// Location of the buffer in output-local coordinates.
    location: Point<f64, Logical>,
    /// Where the oil shows, and the area that's for in output-local coordinates.
    mask: EffectMask,
    area: Rectangle<f64, Logical>,
    oil: ClosingOil,
    start: Instant,
    duration: Duration,
    effect: RefCell<FramebufferEffect>,
    throttle: Rc<OilThrottle>,
}

impl ClosingSurface {
    /// Snapshots `surface` (and its subsurfaces) whose origin is at `location` in output-local
    /// coordinates.
    pub fn new(
        renderer: &mut GlesRenderer,
        surface: &WlSurface,
        location: Point<f64, Logical>,
        scale: f64,
        oil: ClosingOil,
        duration: Duration,
    ) -> anyhow::Result<Self> {
        let _span = tracy_client::span!("ClosingSurface::new");

        let fractional = scale;
        let scale = Scale::from(scale);
        let mut elements = Vec::new();
        push_elements_from_surface_tree(
            renderer,
            surface,
            Point::from((0, 0)),
            scale,
            1.,
            Kind::Unspecified,
            &mut |elem| elements.push(elem),
        );
        anyhow::ensure!(!elements.is_empty(), "surface has no contents");

        let (texture, _sync, geo) = render_to_encompassing_texture(
            renderer,
            scale,
            Transform::Normal,
            Fourcc::Abgr8888,
            &elements,
        )
        .context("error rendering surface to texture")?;

        let buffer =
            TextureBuffer::from_texture(renderer, texture, scale, Transform::Normal, vec![]);
        let origin = geo.loc.to_f64().to_logical(scale);
        let location = location + origin;

        let texture = buffer.texture();
        let mut geo_to_mask = Mat3::IDENTITY;
        if texture.is_y_inverted() {
            geo_to_mask = Mat3::from_translation(glam::Vec2::new(0., 1.))
                * Mat3::from_scale(glam::Vec2::new(1., -1.));
        }
        let mut mask = EffectMask {
            texture: texture.clone(),
            geo_to_mask,
            threshold: oil.mask_threshold,
            softness: EffectMask::SURFACE_SOFTNESS,
        };
        let mut area = Rectangle::new(location, buffer.logical_size());
        if let Some(look) = oil.look {
            let contents = Contents {
                mask: &mask,
                geometry: Rectangle::new(origin, area.size),
                scale: fractional,
                commit: None,
            };
            let (sketched, _) = Sketch::default().update(renderer, &contents, look)?;
            mask = sketched;
            area = look.around(area, fractional);
        }

        Ok(Self {
            buffer,
            location,
            mask,
            area,
            oil,
            start: Instant::now(),
            duration,
            effect: RefCell::new(FramebufferEffect::new()),
            throttle: Rc::new(OilThrottle::default()),
        })
    }

    /// Progress of the closing animation from 0 to 1.
    fn progress(&self) -> f32 {
        if self.duration.is_zero() {
            return 1.;
        }
        (self.start.elapsed().as_secs_f32() / self.duration.as_secs_f32()).clamp(0., 1.)
    }

    pub fn is_done(&self) -> bool {
        self.progress() >= 1.
    }

    /// Renders the fading snapshot and, underneath it, the dissolving oil.
    pub fn render(&self, scale: f64, push: &mut dyn FnMut(ClosingSurfaceRenderElement)) {
        let t = self.progress();
        if t >= 1. {
            return;
        }
        // Keep frames coming until done.
        pace::request_frame(Instant::now() + Duration::from_millis(16));

        // Dissolve the oil along brush strokes on the same progress as the snapshot fades.
        let reveal = 1. - t;

        let elem = TextureRenderElement::from_texture_buffer(
            self.buffer.clone(),
            self.location,
            1. - t,
            None,
            None,
            Kind::Unspecified,
        );
        push(ClosingSurfaceRenderElement::Texture(
            PrimaryGpuTextureRenderElement(elem),
        ));

        let geometry = self.area;
        let mut effect = self.effect.borrow_mut();
        // The reveal changes every frame; the contents behind don't need recomputing for that.
        effect.damage();
        let throttle = OilThrottleFrame {
            throttle: self.throttle.clone(),
            next_recompute: Some(Instant::now() + Duration::from_secs(1)),
            reuse_any_size: true,
            catch_up: true,
        };

        // A sketched patch ends in strokes rather than round corners.
        let radius = if self.oil.look.is_some() {
            CornerRadius::default()
        } else {
            let size = geometry.size;
            self.oil.radius.fit_to(size.w as f32, size.h as f32)
        };
        let params = RenderParams {
            geometry,
            subregion: None,
            clip: Some((geometry, radius)),
            scale,
        };
        let elem = effect.render(
            None,
            params,
            None,
            Some(self.oil.options),
            self.oil.noise,
            self.oil.saturation,
            Some(self.mask.clone()),
            Some(throttle),
            Some(EffectAppearance { reveal, alpha: 1. }),
        );
        push(ClosingSurfaceRenderElement::Oil(elem));
    }
}

crate::niri_render_elements! {
    ClosingSurfaceRenderElement => {
        Texture = PrimaryGpuTextureRenderElement,
        Oil = FramebufferEffectElement,
    }
}

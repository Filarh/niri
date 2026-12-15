//! Oil paint effect over the overview backdrop and inside the workspace cards.
//!
//! While the overview is open, the backdrop around the workspace cards gets painted with the oil
//! effect at `overview-backdrop` strength, and the backdrop visible through the cards (where no
//! windows cover it) at `overview-workspaces` strength. Both paint in along brush strokes with the
//! overview progress, and nothing is rendered while the overview is closed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use smithay::utils::{Logical, Point, Rectangle, Scale, Size};

use crate::layout::workspace::WorkspaceId;
use crate::render_helpers::background_effect::{EffectAppearance, RenderParams};
use crate::render_helpers::framebuffer_effect::{
    FramebufferEffect, FramebufferEffectElement, CROSSFADE,
};
use crate::render_helpers::oil::{self, OilOptions, OilThrottle, OilThrottleFrame};
use crate::utils::region::TransformedRegion;

#[derive(Debug, Default)]
pub struct OverviewOil {
    inner: RefCell<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    backdrop: Option<Effect>,
    workspaces: HashMap<WorkspaceId, Effect>,
    /// When the overview started opening, for painting in over `reveal-ms`.
    opened_at: Option<Instant>,
    /// Overview progress in the last rendered frame.
    last_progress: f32,
    /// The last rendered frame.
    last_frame: oil::FrameId,
}

#[derive(Debug)]
struct Effect {
    effect: FramebufferEffect,
    throttle: Rc<OilThrottle>,
    last_appearance: Option<EffectAppearance>,
    /// When the overview stopped animating, to keep repainting while the result crossfades.
    settled_at: Option<Instant>,
}

impl Effect {
    fn new() -> Self {
        Self {
            effect: FramebufferEffect::new(),
            throttle: Rc::new(OilThrottle::default()),
            last_appearance: None,
            settled_at: None,
        }
    }

    fn render(
        &mut self,
        config: &niri_config::Oil,
        params: RenderParams,
        stroke: f64,
        appearance: EffectAppearance,
        animating: bool,
        is_backdrop: bool,
    ) -> FramebufferEffectElement {
        // Repaint when the appearance changes, e.g. as the overview opens.
        if self.last_appearance != Some(appearance) {
            self.last_appearance = Some(appearance);
            self.effect.damage();
        }

        // While the overview animates, the backdrop behind the cards doesn't change, so keep
        // the last result (scaled to the current size) instead of recomputing every frame. Once
        // the overview settles, the skipped recompute catches up at full quality.
        // After the animation, the scaled result gets recomputed and crossfades into the fresh
        // one; keep repainting until that's done.
        if animating {
            self.settled_at = None;
        } else {
            let settled_at = *self.settled_at.get_or_insert_with(Instant::now);
            if settled_at.elapsed() < CROSSFADE * 2 {
                self.effect.damage();
                oil::request_catch_up(Instant::now() + Duration::from_millis(16));
            }
        }

        let throttle = if animating {
            OilThrottleFrame {
                throttle: self.throttle.clone(),
                next_recompute: Some(Instant::now() + Duration::from_millis(100)),
                reuse_any_size: true,
                // The backdrop behind the workspaces doesn't change while zooming, and keeps its
                // size, so it doesn't need a recompute once the animation settles.
                catch_up: !is_backdrop,
            }
        } else {
            // Rate-limit the recompute, same as for surfaces.
            let next_recompute = self.throttle.next_recompute(config.max_fps);
            if self.throttle.is_pending() {
                match next_recompute {
                    None => self.effect.damage(),
                    Some(next) => oil::request_catch_up(next),
                }
            }
            OilThrottleFrame {
                throttle: self.throttle.clone(),
                next_recompute,
                reuse_any_size: false,
                catch_up: true,
            }
        };

        let mut options = OilOptions::from(*config);
        options.stroke = stroke;
        if is_backdrop {
            // The backdrop is a background covering the whole output, filter it coarser.
            options.downsample = options.downsample.max(3);
        }

        self.effect.render(
            None,
            params,
            None,
            Some(options),
            config.noise as f32,
            config.saturation as f32,
            None,
            Some(throttle),
            Some(appearance),
        )
    }
}

impl OverviewOil {
    pub fn new() -> Self {
        Self::default()
    }

    /// Renders the effect for an output.
    ///
    /// `cards` are the workspace card rectangles in output-local coordinates, and `progress` is
    /// the overview open progress from 0 to 1.
    pub fn render(
        &self,
        config: &niri_config::Oil,
        output_size: Size<f64, Logical>,
        scale: f64,
        cards: &[(WorkspaceId, Rectangle<f64, Logical>)],
        progress: f64,
        push: &mut dyn FnMut(FramebufferEffectElement),
    ) {
        let mut inner = self.inner.borrow_mut();
        let inner = &mut *inner;

        let progress = progress.clamp(0., 1.) as f32;

        // The overview zoom can be faster than the paint-in should be, so when opening, paint in
        // over at least `reveal-ms`. When closing, follow the progress.
        let frame = oil::current_frame();
        let reopened = !frame.follows(inner.last_frame);
        inner.last_frame = frame;
        if reopened || inner.opened_at.is_none() {
            inner.opened_at = Some(Instant::now());
            inner.last_progress = 0.;
        }
        let opening = progress >= inner.last_progress;
        inner.last_progress = progress;
        let mut reveal = progress;
        let duration = Duration::from_millis(u64::from(config.reveal_ms));
        if let (true, Some(opened_at), false) = (opening, inner.opened_at, duration.is_zero()) {
            let t = (opened_at.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.);
            reveal = reveal.min(t * t * (3. - 2. * t));
            if t < 1. {
                oil::request_catch_up(Instant::now() + Duration::from_millis(16));
            }
        }
        let animating = reveal < 1.;
        if config.off || progress <= 0. {
            return;
        }

        // Strengths are stroke lengths relative to the global setting; 0 disables.
        let backdrop_strength = config.overview_backdrop;
        let workspaces_strength = config.overview_workspaces;

        // Inside the cards.
        if workspaces_strength > 0. {
            inner
                .workspaces
                .retain(|id, _| cards.iter().any(|(card, _)| card == id));
            for (id, card) in cards {
                let effect = inner.workspaces.entry(*id).or_insert_with(Effect::new);
                let params = RenderParams {
                    geometry: *card,
                    subregion: None,
                    clip: None,
                    scale,
                };
                let appearance = EffectAppearance { reveal, alpha: 1. };
                push(effect.render(
                    config,
                    params,
                    workspaces_strength,
                    appearance,
                    animating,
                    false,
                ));
            }
        } else {
            inner.workspaces.clear();
        }

        // Around the cards.
        if backdrop_strength > 0. {
            let output = Rectangle::from_size(output_size);
            let output_i32 = output.to_i32_round::<i32>();
            let rects = output_i32.subtract_rects(cards.iter().map(|(_, card)| {
                // Round inwards so that no gap between the backdrop and a card stays unpainted.
                card.to_i32_down::<i32>()
            }));
            if rects.is_empty() {
                return;
            }

            let effect = inner.backdrop.get_or_insert_with(Effect::new);
            let params = RenderParams {
                geometry: output,
                subregion: Some(TransformedRegion {
                    rects: Arc::new(rects),
                    scale: Scale::from(1.),
                    offset: Point::new(0., 0.),
                }),
                clip: None,
                scale,
            };
            let appearance = EffectAppearance { reveal, alpha: 1. };
            // Crossfade the backdrop stroke length from the in-workspace one with the progress,
            // so that the backdrop and the workspaces meet without a seam while zooming.
            let stroke = if workspaces_strength > 0. {
                let reveal = f64::from(reveal);
                workspaces_strength + (backdrop_strength - workspaces_strength) * reveal
            } else {
                backdrop_strength
            };
            push(effect.render(config, params, stroke, appearance, animating, true));
        } else {
            inner.backdrop = None;
        }
    }
}

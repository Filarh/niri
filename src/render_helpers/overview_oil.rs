//! Oil paint effect over the overview backdrop and inside the workspace cards.
//!
//! While the overview is open, the backdrop around the workspace cards gets painted with the oil
//! effect at `overview-backdrop` strength, and the backdrop visible through the cards (where no
//! windows cover it) at `overview-workspaces` strength. Both paint in along brush strokes with the
//! overview progress, and nothing is rendered while the overview is closed.
//!
//! Both effects only see the backdrop (the background layer surfaces placed within it and the
//! backdrop color), which doesn't move as the overview zooms. So each one is computed once over
//! the whole output and shown through a subregion (around or inside the cards), and the result
//! stays geometrically matched at every zoom level. It's kept while the overview is closed and
//! recomputed only when the backdrop or the settings change.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use smithay::utils::{Logical, Point, Rectangle, Scale, Size};

use crate::layout::workspace::WorkspaceId;
use crate::render_helpers::background_effect::{EffectAppearance, RenderParams};
use crate::render_helpers::framebuffer_effect::{FramebufferEffect, FramebufferEffectElement};
use crate::render_helpers::oil::{self, OilOptions, OilThrottle, OilThrottleFrame};
use crate::render_helpers::pace;
use crate::utils::region::TransformedRegion;
use crate::utils::visible::subtract;

#[derive(Debug, Default)]
pub struct OverviewOil {
    inner: RefCell<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    backdrop: Option<Effect>,
    cards: Option<Effect>,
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
    /// Identifies the backdrop contents and settings of the current result.
    key: Option<(u64, OilOptions)>,
}

impl Effect {
    fn new() -> Self {
        Self {
            effect: FramebufferEffect::new_persistent(),
            throttle: Rc::new(OilThrottle::default()),
            last_appearance: None,
            key: None,
        }
    }

    fn render(
        &mut self,
        config: &niri_config::Oil,
        params: RenderParams,
        options: OilOptions,
        appearance: EffectAppearance,
        backdrop_key: u64,
    ) -> FramebufferEffectElement {
        // Repaint when the appearance changes, e.g. as the overview opens.
        if self.last_appearance != Some(appearance) {
            self.last_appearance = Some(appearance);
            self.effect.damage();
        }

        // Recompute only when the backdrop or the settings change; otherwise keep the result.
        let key = Some((backdrop_key, options));
        let changed = self.key != key;
        if changed {
            self.key = key;
            self.effect.damage();
        }
        let throttle = OilThrottleFrame {
            throttle: self.throttle.clone(),
            next_recompute: (!changed).then(|| Instant::now() + Duration::from_secs(3600)),
            reuse_any_size: false,
            catch_up: false,
        };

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
    /// `cards` are the workspace card rectangles in output-local coordinates, `progress` is the
    /// overview open progress from 0 to 1, and `backdrop_key` changes whenever the backdrop
    /// contents change.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &self,
        config: &niri_config::Oil,
        output_size: Size<f64, Logical>,
        scale: f64,
        cards: &[(WorkspaceId, Rectangle<f64, Logical>)],
        progress: f64,
        backdrop_key: u64,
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
                pace::request_frame(Instant::now() + Duration::from_millis(16));
            }
        }
        if config.off || progress <= 0. {
            return;
        }
        let appearance = EffectAppearance { reveal, alpha: 1. };

        let output = Rectangle::from_size(output_size);
        let output_i32 = output.to_i32_round::<i32>();
        // Round the cards the same way for both effects so that they meet without a seam.
        let card_rects: Vec<Rectangle<i32, Logical>> = cards
            .iter()
            .filter_map(|(_, card)| card.to_i32_round().intersection(output_i32))
            .collect();

        let render = |effect: &mut Option<Effect>,
                      strength: f64,
                      rects: Vec<Rectangle<i32, Logical>>,
                      push: &mut dyn FnMut(FramebufferEffectElement)| {
            // Strengths are stroke lengths relative to the global setting; 0 disables.
            if strength <= 0. {
                *effect = None;
                return;
            }
            if rects.is_empty() {
                return;
            }
            let effect = effect.get_or_insert_with(Effect::new);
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
            let mut options = OilOptions::from(*config);
            options.stroke = strength;
            push(effect.render(config, params, options, appearance, backdrop_key));
        };

        // Inside the cards.
        render(
            &mut inner.cards,
            config.overview_workspaces,
            card_rects.clone(),
            push,
        );

        // Around the cards.
        let backdrop_rects = subtract([output_i32], card_rects);
        render(
            &mut inner.backdrop,
            config.overview_backdrop,
            backdrop_rects,
            push,
        );
    }
}

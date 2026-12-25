//! Controls revealed over a fullscreen window when the pointer rests at the top edge.
//!
//! Shows a small pill with "exit fullscreen" and "close" buttons under the top edge, and
//! optionally reveals the top layer-shell layer (bars) over the fullscreen window, like the menu
//! bar of fullscreen apps on macOS. Nothing is rendered or computed unless it's shown.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use niri_config::{Config, CornerRadius};
use ordered_float::NotNan;
use pangocairo::cairo::{self, ImageSurface};
use pangocairo::pango::FontDescription;
use smithay::backend::renderer::element::Kind;
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::gbm::Format as Fourcc;
use smithay::utils::{Logical, Point, Rectangle, Size, Transform};

use crate::animation::{Animation, Clock};
use crate::niri_render_elements;
use crate::render_helpers::background_effect::{EffectAppearance, RenderParams};
use crate::render_helpers::framebuffer_effect::{FramebufferEffect, FramebufferEffectElement};
use crate::render_helpers::memory::MemoryBuffer;
use crate::render_helpers::oil::{OilOptions, OilThrottle, OilThrottleFrame};
use crate::render_helpers::pace;
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::texture::{TextureBuffer, TextureRenderElement};
use crate::utils::{output_size, to_physical_precise_round};

const FONT: &str = "sans 13px";
const PADDING_X: i32 = 16;
const PADDING_Y: i32 = 8;
/// Gap between the pill and the top edge or the revealed top layer.
const MARGIN: f64 = 8.;
/// Distance the pill slides down as it appears.
const SLIDE: f64 = 12.;

/// A button in the controls pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    ExitFullscreen,
    Close,
}

pub struct FullscreenReveal {
    state: State,
    output: Option<Output>,
    /// Height of the revealed top layer exclusive zone, to place the pill under it.
    top_inset: f64,
    pills: RefCell<HashMap<NotNan<f64>, Option<Pill>>>,
    /// Labels and colors the cached pills were rendered with.
    pill_key: RefCell<Option<PillKey>>,
    /// Where the pill was last rendered, in output-local coordinates.
    last_geo: Cell<Option<Rectangle<f64, Logical>>>,
    oil: RefCell<FramebufferEffect>,
    oil_throttle: Rc<OilThrottle>,
    last_reveal: Cell<f32>,

    /// Timer for showing after the pointer rests at the top edge.
    pub arm_timer: Option<RegistrationToken>,
    /// Timer for hiding after the pointer leaves.
    pub hide_timer: Option<RegistrationToken>,

    clock: Clock,
    config: Rc<RefCell<Config>>,
}

enum State {
    Hidden,
    Showing(Animation),
    Visible,
    Hiding(Animation),
}

#[derive(Clone, PartialEq)]
struct PillKey {
    exit_label: String,
    close_label: String,
    background: [f32; 4],
    text: [f32; 4],
}

#[derive(Clone)]
struct Pill {
    buffer: MemoryBuffer,
    /// Button rectangles relative to the pill, in logical coordinates.
    exit: Rectangle<f64, Logical>,
    close: Rectangle<f64, Logical>,
}

niri_render_elements! {
    FullscreenRevealRenderElement => {
        Texture = PrimaryGpuTextureRenderElement,
        Oil = FramebufferEffectElement,
    }
}

impl FullscreenReveal {
    pub fn new(clock: Clock, config: Rc<RefCell<Config>>) -> Self {
        Self {
            state: State::Hidden,
            output: None,
            top_inset: 0.,
            pills: RefCell::new(HashMap::new()),
            pill_key: RefCell::new(None),
            last_geo: Cell::new(None),
            oil: RefCell::new(FramebufferEffect::new()),
            oil_throttle: Rc::new(OilThrottle::default()),
            last_reveal: Cell::new(-1.),
            arm_timer: None,
            hide_timer: None,
            clock,
            config,
        }
    }

    fn animation(&self, from: f64, to: f64) -> Animation {
        let c = self.config.borrow();
        Animation::new(
            self.clock.clone(),
            from,
            to,
            0.,
            c.animations.exit_confirmation_open_close.0,
        )
    }

    fn value(&self) -> f64 {
        match &self.state {
            State::Hidden => 0.,
            State::Showing(anim) | State::Hiding(anim) => anim.clamped_value().clamp(0., 1.),
            State::Visible => 1.,
        }
    }

    /// The output where the controls are shown, if they are.
    pub fn shown_output(&self) -> Option<&Output> {
        match self.state {
            State::Showing(_) | State::Visible => self.output.as_ref(),
            _ => None,
        }
    }

    pub fn show(&mut self, output: Output, top_inset: f64) {
        if self.shown_output() == Some(&output) {
            return;
        }
        self.output = Some(output);
        self.top_inset = top_inset;
        self.state = State::Showing(self.animation(self.value(), 1.));
    }

    pub fn hide(&mut self) {
        if self.shown_output().is_none() {
            return;
        }
        self.state = State::Hiding(self.animation(self.value(), 0.));
    }

    pub fn advance_animations(&mut self) {
        match &mut self.state {
            State::Showing(anim) => {
                if anim.is_done() {
                    self.state = State::Visible;
                }
            }
            State::Hiding(anim) => {
                if anim.is_clamped_done() {
                    self.state = State::Hidden;
                    self.output = None;
                    self.last_geo.set(None);
                }
            }
            State::Hidden | State::Visible => (),
        }
    }

    pub fn are_animations_ongoing(&self) -> bool {
        matches!(self.state, State::Showing(_) | State::Hiding(_))
    }

    /// Bottom of the area where the pointer keeps the controls shown, in output-local
    /// coordinates.
    pub fn hover_zone_bottom(&self) -> f64 {
        let pill_bottom = self.last_geo.get().map_or(0., |geo| geo.loc.y + geo.size.h);
        f64::max(self.top_inset, pill_bottom) + MARGIN
    }

    /// The button under `pos` (in output-local coordinates) on `output`, if any.
    pub fn button_at(&self, output: &Output, pos: Point<f64, Logical>) -> Option<Button> {
        if self.shown_output() != Some(output) {
            return None;
        }
        let geo = self.last_geo.get()?;
        let pills = self.pills.borrow();
        let scale = output.current_scale().fractional_scale();
        let pill = pills.get(&NotNan::new(scale).ok()?)?.as_ref()?;
        let rel = pos - geo.loc;
        if pill.exit.contains(rel) {
            Some(Button::ExitFullscreen)
        } else if pill.close.contains(rel) {
            Some(Button::Close)
        } else {
            None
        }
    }

    fn pill(&self, scale: f64) -> Option<Pill> {
        let config = self.config.borrow();
        let reveal = &config.fullscreen_reveal;
        let key = PillKey {
            exit_label: reveal.exit_label.clone(),
            close_label: reveal.close_label.clone(),
            background: reveal.background_color.to_array_unpremul(),
            text: reveal.text_color.to_array_unpremul(),
        };
        drop(config);

        let mut pill_key = self.pill_key.borrow_mut();
        let mut pills = self.pills.borrow_mut();
        if pill_key.as_ref() != Some(&key) {
            pills.clear();
            *pill_key = Some(key.clone());
        }

        pills
            .entry(NotNan::new(scale).ok()?)
            .or_insert_with(|| match render_pill(scale, &key) {
                Ok(pill) => Some(pill),
                Err(err) => {
                    warn!("error rendering fullscreen controls: {err:?}");
                    None
                }
            })
            .clone()
    }

    pub fn render<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        output: &Output,
        push: &mut dyn FnMut(FullscreenRevealRenderElement),
    ) {
        if self.output.as_ref() != Some(output) || matches!(self.state, State::Hidden) {
            return;
        }
        let config = self.config.borrow();
        let reveal_config = config.fullscreen_reveal.clone();
        let oil_config = config.oil;
        drop(config);
        if !reveal_config.controls {
            return;
        }

        let value = self.value();
        let scale = output.current_scale().fractional_scale();
        let output_size = output_size(output);

        let Some(pill) = self.pill(scale) else {
            return;
        };
        let size = pill.buffer.logical_size();
        let Ok(buffer) =
            TextureBuffer::from_memory_buffer(renderer.as_gles_renderer(), &pill.buffer)
        else {
            return;
        };

        // Slide down a little while fading in, starting below the revealed top layer so as not to
        // pass through it.
        let target_y = self.top_inset + MARGIN;
        let y = target_y - SLIDE * (1. - value);
        let x = (output_size.w - size.w) / 2.;
        let location = Point::from((x, y))
            .to_physical_precise_round(scale)
            .to_logical(scale);
        let geo = Rectangle::new(location, size);
        self.last_geo.set(Some(geo));

        let elem = TextureRenderElement::from_texture_buffer(
            buffer,
            location,
            value as f32,
            None,
            None,
            Kind::Unspecified,
        );
        push(FullscreenRevealRenderElement::Texture(
            PrimaryGpuTextureRenderElement(elem),
        ));

        // Oil paint behind the pill, painting in with it.
        if reveal_config.oil && !oil_config.off {
            let reveal = value as f32;
            let mut effect = self.oil.borrow_mut();
            if self.last_reveal.get() != reveal {
                self.last_reveal.set(reveal);
                effect.damage();
            }

            let throttle = if self.are_animations_ongoing() {
                // The pill slides over mostly unchanging contents; reuse the last result.
                OilThrottleFrame {
                    throttle: self.oil_throttle.clone(),
                    next_recompute: Some(Instant::now() + Duration::from_millis(100)),
                    reuse_any_size: true,
                    catch_up: true,
                }
            } else {
                let next_recompute = self
                    .oil_throttle
                    .next_recompute(oil_config.max_fps, size.w * size.h * scale * scale);
                if self.oil_throttle.is_pending() {
                    match next_recompute {
                        None => effect.damage(),
                        Some(next) => pace::request_frame(next),
                    }
                }
                OilThrottleFrame {
                    throttle: self.oil_throttle.clone(),
                    next_recompute,
                    reuse_any_size: false,
                    catch_up: true,
                }
            };

            let radius = CornerRadius::from(size.h as f32 / 2.);
            let params = RenderParams {
                geometry: geo,
                subregion: None,
                clip: Some((geo, radius)),
                scale,
            };
            let elem = effect.render(
                None,
                params,
                None,
                Some(OilOptions::from(oil_config)),
                oil_config.noise as f32,
                oil_config.saturation as f32,
                None,
                Some(throttle),
                Some(EffectAppearance { reveal, alpha: 1. }),
            );
            push(FullscreenRevealRenderElement::Oil(elem));
        }
    }
}

fn render_pill(scale: f64, key: &PillKey) -> anyhow::Result<Pill> {
    let _span = tracy_client::span!("fullscreen_reveal::render_pill");

    let padding_x = to_physical_precise_round::<i32>(scale, PADDING_X);
    let padding_y = to_physical_precise_round::<i32>(scale, PADDING_Y);

    let mut font = FontDescription::from_string(FONT);
    font.set_absolute_size(to_physical_precise_round(scale, font.size()));

    let measure = |text: &str| -> anyhow::Result<(i32, i32)> {
        let surface = ImageSurface::create(cairo::Format::ARgb32, 0, 0)?;
        let cr = cairo::Context::new(&surface)?;
        let layout = pangocairo::functions::create_layout(&cr);
        layout.context().set_round_glyph_positions(false);
        layout.set_font_description(Some(&font));
        layout.set_text(text);
        Ok(layout.pixel_size())
    };

    let exit_label = format!("⤢  {}", key.exit_label);
    let close_label = format!("✕  {}", key.close_label);
    let (exit_w, exit_h) = measure(&exit_label)?;
    let (close_w, close_h) = measure(&close_label)?;

    let height = exit_h.max(close_h) + padding_y * 2;
    let exit_width = exit_w + padding_x * 2;
    let close_width = close_w + padding_x * 2;
    let width = exit_width + close_width;

    let surface = ImageSurface::create(cairo::Format::ARgb32, width, height)?;
    let cr = cairo::Context::new(&surface)?;

    // Rounded pill background.
    let r = f64::from(height) / 2.;
    let (w, h) = (f64::from(width), f64::from(height));
    cr.new_sub_path();
    cr.arc(
        w - r,
        r,
        r,
        -std::f64::consts::FRAC_PI_2,
        std::f64::consts::FRAC_PI_2,
    );
    cr.arc(
        r,
        r,
        r,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::FRAC_PI_2 * 3.,
    );
    cr.close_path();
    let [br, bg, bb, ba] = key.background;
    cr.set_source_rgba(br.into(), bg.into(), bb.into(), ba.into());
    cr.fill()?;

    // Separator between the buttons.
    let [tr, tg, tb, ta] = key.text;
    cr.set_source_rgba(tr.into(), tg.into(), tb.into(), f64::from(ta) * 0.3);
    cr.set_line_width(scale.max(1.));
    cr.move_to(f64::from(exit_width), h * 0.25);
    cr.line_to(f64::from(exit_width), h * 0.75);
    cr.stroke()?;

    // Labels.
    cr.set_source_rgba(tr.into(), tg.into(), tb.into(), ta.into());
    for (text, x, text_h) in [
        (&exit_label, padding_x, exit_h),
        (&close_label, exit_width + padding_x, close_h),
    ] {
        cr.move_to(f64::from(x), f64::from((height - text_h) / 2));
        let layout = pangocairo::functions::create_layout(&cr);
        layout.context().set_round_glyph_positions(false);
        layout.set_font_description(Some(&font));
        layout.set_text(text);
        pangocairo::functions::show_layout(&cr, &layout);
    }
    drop(cr);

    let data = surface.take_data().unwrap();
    let buffer = MemoryBuffer::new(
        data.to_vec(),
        Fourcc::Argb8888,
        (width, height),
        scale,
        Transform::Normal,
    );

    let to_logical = |x: i32, w: i32| {
        Rectangle::new(
            Point::from((f64::from(x) / scale, 0.)),
            Size::from((f64::from(w) / scale, f64::from(height) / scale)),
        )
    };

    Ok(Pill {
        buffer,
        exit: to_logical(0, exit_width),
        close: to_logical(exit_width, close_width),
    })
}

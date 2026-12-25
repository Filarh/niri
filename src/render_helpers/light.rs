//! Light that the pointer casts on the relief of painted surfaces.
//!
//! The light isn't a layer of its own: every surface that has relief lights itself while it's
//! drawn, with the function from `relief.frag`. This module only knows where the light is, and
//! damages the area around it when it moves.

use niri_config::PointerLight as Config;
use smithay::backend::renderer::gles::{GlesFrame, Uniform, UniformName, UniformType};
use smithay::backend::renderer::Frame as _;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size};
use std::cell::{Cell, RefCell};

use super::damage::{ExtraDamage, ExtraDamageElement};
use super::pace::Pace;
use crate::utils::get_monotonic_time;
use crate::utils::visible::subtract;

/// Moves smaller than this many logical pixels don't move the light.
const MIN_MOVE: f64 = 2.;

/// How far the light gets at most, relative to its radius: it's uneven, and as big as a disc of that
/// radius altogether.
const UNEVEN_REACH: f64 = 1.3;

thread_local! {
    /// The light of the output being rendered.
    static CURRENT: Cell<Option<Light>> = const { Cell::new(None) };
    /// Areas of the framebuffer effects of that output, front to back.
    static EFFECTS: RefCell<Vec<Rectangle<i32, Physical>>> = const { RefCell::new(Vec::new()) };
}

/// What something that gets lit is made of.
#[derive(Debug, Clone, Copy)]
pub enum Material {
    /// Oil paint, which is mostly seen through a translucent surface.
    Oil,
    /// Contents of a client's surface, a glaze over the paint when translucent.
    Surface,
    /// A solid color with painted edges.
    Edge,
    /// Wet paint, the glossiest.
    Wet,
}

/// Light on an output, in its physical coordinates.
#[derive(Debug, Clone, Copy)]
pub struct Light {
    pos: Point<f64, Physical>,
    output_size: Size<i32, Physical>,
    radius: f64,
    strength: f32,
    glaze: f32,
    color: [f32; 3],
}

/// Keeps track of the light on one output.
#[derive(Debug, Default)]
pub struct PointerLight {
    config: Config,
    /// Where the light is, or last was if it isn't lit.
    pos: Point<f64, Logical>,
    lit: bool,
    pace: Pace,
    damage: ExtraDamage,
}

impl PointerLight {
    /// Moves the light to the pointer, or puts it out if the pointer isn't on this output.
    ///
    /// Returns from where to where a light that was already lit has moved.
    pub fn update(
        &mut self,
        config: Config,
        pointer: Option<Point<f64, Logical>>,
    ) -> Option<(Point<f64, Logical>, Point<f64, Logical>)> {
        if self.config != config {
            self.config = config;
            self.damage.damage_all();
        }

        let Some(pos) = pointer.filter(|_| config.on) else {
            if self.lit {
                self.lit = false;
                self.damage.damage_all();
            }
            return None;
        };

        let from = self.lit.then_some(self.pos);
        if from.is_none() {
            self.lit = true;
            self.damage.damage_all();
        } else {
            let moved = pos - self.pos;
            if moved.x.abs().max(moved.y.abs()) < MIN_MOVE {
                return None;
            }

            // Lighting a new place repaints it, so don't do that on every frame of a fast display.
            if self
                .pace
                .step(get_monotonic_time(), config.max_fps)
                .is_none()
            {
                return None;
            }
        }

        self.pos = pos;
        from.map(|from| (from, pos))
    }

    fn reach(&self) -> f64 {
        self.config.radius * UNEVEN_REACH
    }

    /// Lights the output that is about to be rendered, and returns the element that repaints the
    /// lit area when the light moves.
    ///
    /// The element must go in front of everything that gets lit: damage in front of a framebuffer
    /// effect redraws it without computing it again.
    ///
    /// With `keep`, it's there without light too, since removing an element recomputes all effects.
    pub fn light_output(
        &self,
        scale: f64,
        output_size: Size<i32, Physical>,
        keep: bool,
    ) -> Option<ExtraDamageElement> {
        if !self.config.on || !(self.lit || keep) {
            return None;
        }

        if self.lit {
            CURRENT.set(Some(Light {
                pos: self.pos.to_physical(scale),
                output_size,
                radius: self.reach() * scale,
                strength: self.config.strength as f32,
                glaze: self.config.glaze as f32,
                color: [
                    self.config.color.r,
                    self.config.color.g,
                    self.config.color.b,
                ],
            }));
        }

        let radius = Point::from((self.reach(), self.reach()));
        let size = Size::from((self.reach(), self.reach())).upscale(2.);
        Some(self.damage.render(Rectangle::new(self.pos - radius, size)))
    }
}

/// Whether the output being rendered is lit; call while creating elements.
pub fn is_lit() -> bool {
    CURRENT.get().is_some()
}

/// Whether the light can reach an area of the output being rendered.
pub fn reaches(area: Rectangle<i32, Physical>) -> bool {
    CURRENT.get().is_some_and(|light| {
        let nearest = light.pos.constrain(area.to_f64());
        let away = light.pos - nearest;
        away.x.hypot(away.y) <= light.radius
    })
}

/// Puts out the light until the returned value is dropped, for rendering into something that isn't
/// the output itself.
#[must_use]
pub fn suspend() -> Suspended {
    Suspended(CURRENT.take())
}

pub struct Suspended(Option<Light>);

impl Drop for Suspended {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

/// Puts out the light for the output that is about to be rendered.
pub fn put_out() {
    CURRENT.set(None);
    EFFECTS.with_borrow_mut(Vec::clear);
}

/// Notes a framebuffer effect on the output being rendered; call front to back.
pub fn add_effect(area: Rectangle<i32, Physical>) {
    EFFECTS.with_borrow_mut(|effects| effects.push(area));
}

/// The framebuffer effects in front of an element.
///
/// An effect keeps a copy of what's behind it, so that must not be lit: the light would stay in the
/// copy after the pointer is gone.
#[derive(Debug, Clone, Copy)]
pub struct InFront(usize);

impl InFront {
    /// Call when creating an element, which happens front to back.
    pub fn now() -> Self {
        Self(EFFECTS.with_borrow(Vec::len))
    }

    /// Splits the damage of an element at `dst` into what's lit and what isn't.
    ///
    /// Returns `None` if nothing in front is in the way of the light.
    pub fn split_damage(
        self,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
    ) -> Option<[Vec<Rectangle<i32, Physical>>; 2]> {
        let area = CURRENT.get()?.area().intersection(dst)?;
        EFFECTS.with_borrow(|effects| {
            let effects = effects.get(..self.0)?;
            if !effects.iter().any(|effect| effect.overlaps(area)) {
                return None;
            }

            let to_local = |mut rect: Rectangle<i32, Physical>| {
                rect.loc -= dst.loc;
                rect
            };
            let area = to_local(area);
            let lit = subtract(
                damage.iter().filter_map(|rect| rect.intersection(area)),
                effects.iter().copied().map(to_local),
            );
            let unlit = subtract(damage.iter().copied(), lit.iter().copied());
            Some([lit, unlit])
        })
    }
}

/// What to draw, lit or not, given the result of [`InFront::split_damage()`].
pub fn parts<'a>(
    split: &'a Option<[Vec<Rectangle<i32, Physical>>; 2]>,
    damage: &'a [Rectangle<i32, Physical>],
) -> impl Iterator<Item = (bool, &'a [Rectangle<i32, Physical>])> {
    let [lit, unlit] = match split {
        Some([lit, unlit]) => [&lit[..], &unlit[..]],
        None => [damage, &[]],
    };
    [(true, lit), (false, unlit)]
        .into_iter()
        .filter(|(_, damage)| !damage.is_empty())
}

impl Light {
    /// Everything that the light can reach.
    fn area(&self) -> Rectangle<i32, Physical> {
        let radius = Point::from((self.radius, self.radius));
        let size = Size::from((self.radius, self.radius)).upscale(2.);
        Rectangle::new(self.pos - radius, size).to_i32_up()
    }
}

/// Declarations of `uniforms()`.
pub fn uniform_names() -> [UniformName<'static>; 3] {
    [
        UniformName::new("niri_light", UniformType::_4f),
        UniformName::new("niri_light_color", UniformType::_3f),
        UniformName::new("niri_light_material", UniformType::_2f),
    ]
}

/// Uniforms for `relief.frag`, without light if there's no `material`; call while drawing.
pub fn uniforms(frame: &GlesFrame<'_, '_>, material: Option<Material>) -> [Uniform<'static>; 3] {
    let output_size = frame.output_size();
    // Something of a different size is a texture or a screencast rather than the output.
    let light = CURRENT.get().filter(|l| l.output_size == output_size);

    let Some((light, material)) = light.zip(material) else {
        return [
            Uniform::new("niri_light", [0f32; 4]),
            Uniform::new("niri_light_color", [0f32; 3]),
            Uniform::new("niri_light_material", [0f32; 2]),
        ];
    };

    let pos = frame
        .transformation()
        .transform_point_in(light.pos, &output_size.to_f64());
    let (steepness, glaze, strength) = match material {
        Material::Oil => (16., 0., light.strength * 1.6),
        Material::Surface => (3., light.glaze, light.strength),
        Material::Edge => (1.5, 0., light.strength),
        Material::Wet => (9., 0., light.strength * 1.6),
    };

    [
        Uniform::new(
            "niri_light",
            [pos.x as f32, pos.y as f32, light.radius as f32, strength],
        ),
        Uniform::new("niri_light_color", light.color),
        Uniform::new("niri_light_material", [steepness, glaze]),
    ]
}

#[cfg(test)]
mod tests {
    use smithay::backend::renderer::damage::OutputDamageTracker;
    use smithay::backend::renderer::element::{Element, Id, RenderElement};
    use smithay::backend::renderer::utils::CommitCounter;
    use smithay::backend::renderer::Renderer;
    use smithay::utils::user_data::UserDataMap;
    use smithay::utils::{Buffer, Scale, Transform};

    use super::*;
    use crate::niri_render_elements;

    fn config() -> Config {
        Config {
            on: true,
            ..Config::default()
        }
    }

    fn output() -> Size<i32, Physical> {
        Size::from((1000, 500))
    }

    #[test]
    fn stays_put_without_motion() {
        let mut light = PointerLight::default();
        light.update(config(), Some(Point::from((100., 100.))));
        let a = light.light_output(1., output(), true).unwrap();
        light.update(config(), Some(Point::from((101., 100.))));
        let b = light.light_output(1., output(), true).unwrap();
        put_out();

        assert_eq!(a.geometry(1f64.into()), b.geometry(1f64.into()));
        assert_eq!(a.current_commit(), b.current_commit());
    }

    #[test]
    fn repaints_once_when_put_out() {
        let mut light = PointerLight::default();
        light.update(config(), Some(Point::from((100., 100.))));
        let a = light.light_output(1., output(), true).unwrap();
        light.update(config(), None);
        put_out();
        let b = light.light_output(1., output(), true).unwrap();
        light.update(config(), None);
        let c = light.light_output(1., output(), true).unwrap();

        assert!(CURRENT.get().is_none());
        assert_ne!(a.current_commit(), b.current_commit());
        assert_eq!(b.current_commit(), c.current_commit());
    }

    #[test]
    fn suspending_puts_out_the_light_for_a_while() {
        let mut light = PointerLight::default();
        light.update(config(), Some(Point::from((100., 100.))));
        light.light_output(1., output(), true);
        {
            let _guard = suspend();
            assert!(CURRENT.get().is_none());
        }
        assert!(CURRENT.get().is_some());
        put_out();
    }

    #[test]
    fn behind_effects_is_unlit() {
        put_out();
        let mut light = PointerLight::default();
        light.update(config(), Some(Point::from((300., 200.))));
        light.light_output(1., output(), true);

        let dst = Rectangle::new(Point::from((100, 0)), Size::from((800, 500)));
        let damage = [Rectangle::from_size(dst.size)];
        let window = InFront::now();
        add_effect(Rectangle::new(Point::from((0, 0)), Size::from((300, 500))));
        let wallpaper = InFront::now();

        assert!(window.split_damage(dst, &damage).is_none());
        let [lit, unlit] = wallpaper.split_damage(dst, &damage).unwrap();
        let area = |rects: &[Rectangle<i32, Physical>]| -> i32 {
            rects.iter().map(|rect| rect.size.w * rect.size.h).sum()
        };
        // Relative to the element: the effect ends at 200.
        assert!(lit.iter().all(|rect| rect.loc.x >= 200));
        assert_eq!(area(&lit) + area(&unlit), 800 * 500);
        put_out();
    }

    #[test]
    fn off_has_no_element() {
        let mut light = PointerLight::default();
        light.update(Config::default(), Some(Point::from((100., 100.))));
        assert!(light.light_output(1., output(), true).is_none());
    }

    /// Something with the size of the output that keeps a copy of what's behind it.
    #[derive(Debug)]
    struct Effect(Id);

    impl Element for Effect {
        fn id(&self) -> &Id {
            &self.0
        }

        fn current_commit(&self) -> CommitCounter {
            CommitCounter::default()
        }

        fn src(&self) -> Rectangle<f64, Buffer> {
            Rectangle::from_size(Size::from((1., 1.)))
        }

        fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
            Rectangle::from_size(output())
        }

        fn is_framebuffer_effect(&self) -> bool {
            true
        }
    }

    niri_render_elements! {
        TestElement => {
            Light = ExtraDamageElement,
            Effect = Effect,
        }
    }

    impl<R: Renderer> RenderElement<R> for Effect {
        fn draw(
            &self,
            _frame: &mut R::Frame<'_, '_>,
            _src: Rectangle<f64, Buffer>,
            _dst: Rectangle<i32, Physical>,
            _damage: &[Rectangle<i32, Physical>],
            _opaque_regions: &[Rectangle<i32, Physical>],
            _cache: Option<&UserDataMap>,
        ) -> Result<(), R::Error> {
            Ok(())
        }
    }

    #[test]
    fn moving_repaints_a_small_area_without_recapturing_effects() {
        let id = Id::new();
        let mut tracker = OutputDamageTracker::new(output(), 1., Transform::Normal);
        let mut light = PointerLight::default();
        let mut frame = |x: f64| {
            light.pace = Pace::default();
            light.update(config(), Some(Point::from((x, 250.))));
            let elem = light.light_output(1., output(), true).unwrap();
            put_out();
            let elements = [TestElement::from(elem), Effect(id.clone()).into()];
            let (damage, states) = tracker.damage_output(1, &elements).unwrap();
            let area: i32 = damage
                .into_iter()
                .flatten()
                .map(|rect| rect.size.w * rect.size.h)
                .sum();
            (area, states.states[&id].needs_capture)
        };

        frame(300.);
        // The effect captured on its first frame; that takes one more frame to settle.
        frame(300.);
        assert_eq!(frame(300.), (0, false));

        let (area, captured) = frame(310.);
        assert!(!captured);
        // The old and the new place overlap.
        let across = (config().radius * UNEVEN_REACH * 2.) as i32;
        assert!(area > 0 && area <= (across + 20) * (across + 10), "{area}");
    }
}

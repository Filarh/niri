//! Wet paint: blots that glide, spread, thin out and dry. Pure: time and randomness come in from the
//! caller.

use fastrand::Rng;
use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::utils::grooves::Grooves;
use crate::utils::visible::Visible;

/// Thickness below which paint doesn't cover the canvas anymore.
pub const THIN: f32 = 0.2;

/// How far a blot reaches with its lobes, relative to its radius. Matches `ink_blot.frag`.
pub const REACH: f64 = 1.6;

/// How far paint creeps along the grain of the canvas, in logical pixels.
pub const CREEP: f64 = 22.;

/// Slows down paint that is pushed only a bit, per second.
const DRAG: f64 = 3.2;
/// Distance over which paint gets pushed at half the drag, in logical pixels: it starts out alike,
/// but creeps on for longer.
const LONG: f64 = 240.;
/// How long paint stays, in times that it takes to slow down.
const LIFE: f64 = 5.2;
/// Part of its life after which paint starts to dry.
const WET_UNTIL: f64 = 0.4;
/// Wetness at which the last of it can't be seen anymore.
const DRY: f64 = 0.02;
/// Growth of the area of a blot while it slows down, relative to its first area.
const SPREAD: f64 = 0.6;
/// Thickness that paint levels out to: it dries as a thin film rather than shrinking.
const FILM: f64 = 0.36;
/// Most blots at once.
const MAX_BLOTS: usize = 320;
/// How much faster paint dries when there's no room for more.
const CROWDED: f64 = 2.5;
/// Part of that for paint that runs far, which would be cut short.
const CROWDED_RUN: f64 = 0.35;
/// How fast paint that glides turns to where it should go, per second.
const STEER: f64 = 3.5;
/// How much of where it goes is up to the strokes of the canvas: the rest is where it was pushed.
const STROKES: f64 = 0.62;
/// Most of that, however much it may wind: it has to get somewhere.
const MAX_STROKES: f64 = 0.92;

/// Distance from which on paint leaves a tail, in logical pixels.
const TAIL_FROM: f64 = 110.;
/// Smallest radius of paint that does, in logical pixels: droplets fly over the canvas.
const TAIL_RADIUS: f64 = 13.;
/// The same for paint in a lane, which is finer.
const LANE_TAIL_RADIUS: f64 = 5.;
/// How much faster that glides, and is gone.
const LANE_HURRY: f64 = 1.7;
/// How much longer than wide it is at rest: a stroke rather than a blot.
const LANE_STRETCH: f64 = 1.8;
/// How far apart the bits of a tail are, relative to their radius, so that they flow together.
const TAIL_GAP: f64 = 0.85;
/// Speed below which it doesn't anymore, in logical pixels per second.
const TAIL_SPEED: f64 = 16.;
/// Most bits of tails at once, so that there's room for new paint, and for tails when it's loud.
const MAX_TAILS: usize = 130;
/// How far around it the pointer drags wet paint along, in logical pixels.
const STIR_REACH: f64 = 70.;
/// How much of the speed of the pointer paint takes.
const STIR: f64 = 2.2;
/// Speed at which a blot is stretched to twice its length, in logical pixels per second.
const STRETCH_SPEED: f64 = 420.;

/// Radius from which on a blot is as uneven as it gets, in logical pixels.
const UNEVEN_FROM: f64 = 26.;

/// Color of paint, as a place in the palette: it changes along with the palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pigment {
    /// From 0 for the bass to 1 for the highs.
    pub pitch: f32,
    /// From 0 for calm to 1 for the hardest beats.
    pub heat: f32,
}

/// A blot of wet paint, in logical pixels and seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blot {
    pub pos: Point<f64, Logical>,
    pub velocity: Point<f64, Logical>,
    pub radius: f64,
    pub thickness: f64,
    pub pigment: Pigment,
    /// Picks the shape.
    pub seed: f32,
    first_radius: f64,
    first_thickness: f64,
    /// Unit vector in the direction that it was pushed.
    aim: Point<f64, Logical>,
    /// Slows it down, per second.
    drag: f64,
    /// How much of its life is over, from 0 to 1.
    age: f64,
    /// How far it glided since it left the last bit of its tail, if it leaves one.
    tail: Option<f64>,
    /// Whether it's a bit of such a tail.
    is_tail: bool,
    /// How much longer than wide it is at rest.
    slim: f64,
}

impl Blot {
    /// A blot that gets pushed in a direction and comes to rest after `distance`.
    pub fn pushed(
        pos: Point<f64, Logical>,
        direction: Point<f64, Logical>,
        distance: f64,
        radius: f64,
        thickness: f64,
        pigment: Pigment,
        seed: f32,
    ) -> Self {
        let drag = DRAG / (1. + distance / LONG);
        Self {
            pos,
            velocity: direction.upscale(distance * drag),
            radius,
            thickness,
            pigment,
            seed,
            first_radius: radius,
            first_thickness: thickness,
            aim: direction,
            drag,
            age: 0.,
            tail: (distance > TAIL_FROM && radius > TAIL_RADIUS).then_some(0.),
            is_tail: false,
            slim: 1.,
        }
    }

    /// The same blot in a lane next to others: it gets as far, but faster.
    pub fn in_lane(self) -> Self {
        let distance = self.speed() / self.drag;
        Self {
            velocity: self.velocity.upscale(LANE_HURRY),
            drag: self.drag * LANE_HURRY,
            slim: LANE_STRETCH,
            tail: (distance > TAIL_FROM && self.radius > LANE_TAIL_RADIUS).then_some(0.),
            ..self
        }
    }

    /// How wet it is, from 1 to 0 for dry: dry paint can't be seen, and it gets there smoothly.
    pub fn wetness(&self) -> f64 {
        let t = ((self.age - WET_UNTIL) / (1. - WET_UNTIL)).clamp(0., 1.);
        1. - t * t * (3. - 2. * t)
    }

    pub fn speed(&self) -> f64 {
        self.velocity.x.hypot(self.velocity.y)
    }

    /// Unit vector in the direction that it glides.
    pub fn axis(&self) -> Point<f64, Logical> {
        let speed = self.speed();
        if speed > 0. {
            self.velocity.downscale(speed)
        } else {
            Point::from((1., 0.))
        }
    }

    /// How much longer than wide it is, in the direction it glides.
    pub fn stretch(&self) -> f64 {
        self.slim * (1. + (self.speed() / STRETCH_SPEED).min(1.5))
    }

    /// How uneven its shape is, from 0 to 1: little drops are round.
    pub fn uneven(&self) -> f32 {
        (self.radius / UNEVEN_FROM).min(1.) as f32
    }

    /// Everything that it can touch.
    pub fn area(&self) -> Rectangle<f64, Logical> {
        let reach = self.radius * REACH * self.stretch() + CREEP;
        Rectangle::new(
            self.pos - Point::from((reach, reach)),
            Size::from((reach, reach)).upscale(2.),
        )
    }

    /// Where it gets drawn, and how far the paint creeps from there. Closer than [`Self::area()`],
    /// which is the same in all directions.
    pub fn bounds(&self) -> Rectangle<f64, Logical> {
        // Around an ellipse, which is what the lobes stay in.
        let axis = self.axis();
        let across = self.radius * REACH;
        let along = across * self.stretch();
        let reach = |along_axis: f64, across_axis: f64| {
            (along * along_axis).hypot(across * across_axis) + CREEP
        };
        let reach = Point::from((reach(axis.x, axis.y), reach(axis.y, axis.x)));
        Rectangle::from_extremities(self.pos - reach, self.pos + reach)
    }

    /// Turns it towards the stroke of the canvas that it's on.
    fn follow(&mut self, dt: f64, grooves: &Grooves, winding: f64, canvas: Size<f64, Logical>) {
        let speed = self.speed();
        if speed < 1. {
            return;
        }
        if let Some((along, clear)) = grooves.along(canvas, self.pos, self.aim) {
            // It winds along the strokes, but doesn't lose its way.
            let strokes = (STROKES * winding).min(MAX_STROKES) * clear;
            let to = self.aim.upscale(1. - strokes) + along.upscale(strokes);
            let turned = 1. - (-STEER * winding * dt).exp();
            let velocity = self.velocity.upscale(1. - turned) + to.upscale(speed * turned);
            let length = velocity.x.hypot(velocity.y);
            if length > 0. {
                self.velocity = velocity.upscale(speed / length);
            }
        }
    }

    /// It dries `hurry` times faster on top.
    fn advance(&mut self, dt: f64, hurry: f64) {
        // Exact for any step, so that the paint moves alike at any frame rate.
        let slowed = (-self.drag * dt).exp();
        let glided = self.velocity.upscale((1. - slowed) / self.drag);
        self.pos += glided;
        self.velocity = self.velocity.upscale(slowed);
        if let Some(tail) = &mut self.tail {
            *tail += glided.x.hypot(glided.y);
        }

        // The same paint over a bigger area is thinner.
        let first = self.first_radius * self.first_radius;
        let grown = self.radius * self.radius + SPREAD * self.drag * dt * first;
        self.radius = grown.sqrt();
        self.thickness = FILM + (self.first_thickness - FILM) * first / grown;
        let hurry = if self.tail.is_some() {
            hurry * CROWDED_RUN
        } else {
            hurry
        };
        self.age += dt * (1. + hurry) * self.drag / LIFE;
    }

    /// The bit of its tail that it leaves behind now, if it does.
    fn leave_tail(&mut self) -> Option<Self> {
        // Drawn out to a point where it came from, and as wide as the paint that it follows.
        let left = self.speed() / (self.speed() + STRETCH_SPEED);
        let radius = self.first_radius * (0.8 - 0.6 * left);
        let gap = radius * TAIL_GAP * self.slim;
        let tail = self.tail.as_mut().filter(|tail| **tail >= gap)?;
        *tail = 0.;
        if self.speed() < TAIL_SPEED {
            self.tail = None;
            return None;
        }

        let rest = radius * 0.5;
        let thickness = FILM + (self.thickness - FILM) * 0.7;
        Some(Self {
            velocity: self.axis().upscale(rest * self.drag),
            radius,
            first_radius: radius,
            thickness,
            first_thickness: thickness,
            // Any other shape.
            seed: (self.seed * 1.618 + 3.7) % 64.,
            tail: None,
            is_tail: true,
            ..*self
        })
    }
}

/// All the wet paint on a canvas.
#[derive(Debug, Default)]
pub struct Pool {
    blots: Vec<Blot>,
}

impl Pool {
    pub fn is_empty(&self) -> bool {
        self.blots.is_empty()
    }

    pub fn blots(&self) -> &[Blot] {
        &self.blots
    }

    /// How full it is, from 0 to 1.
    fn crowd(&self) -> f64 {
        self.blots.len() as f64 / MAX_BLOTS as f64
    }

    /// Adds a blot if there's room. None ever makes place for it, since that would show; they dry
    /// faster instead.
    pub fn add(&mut self, blot: Blot) {
        if self.blots.len() < MAX_BLOTS {
            self.blots.push(blot);
        }
    }

    /// Advances the paint by `dt` seconds, and lets go of what can't be seen anymore: what has
    /// dried, and what has gone where `canvas` isn't visible.
    ///
    /// `grooves` come with how much it winds along them, 1 for the usual.
    pub fn advance(
        &mut self,
        dt: f64,
        canvas: &Visible,
        size: Size<f64, Logical>,
        grooves: Option<(&Grooves, f64)>,
    ) {
        let hurry = CROWDED * self.crowd().powi(2);
        let mut tails = Vec::new();
        self.blots.retain_mut(|blot| {
            if let Some((grooves, winding)) = grooves {
                blot.follow(dt, grooves, winding, size);
            }
            blot.advance(dt, hurry);
            let seen = blot.wetness() > DRY && canvas.overlaps(blot.area());
            if seen {
                tails.extend(blot.leave_tail());
            }
            seen
        });

        let tailing = self.blots.iter().filter(|blot| blot.is_tail).count();
        let room = MAX_TAILS.saturating_sub(tailing);
        tails.truncate(room.min(MAX_BLOTS.saturating_sub(self.blots.len())));
        self.blots.extend(tails);
    }

    /// Drags wet paint along with something that moved from `from` to `to`.
    pub fn stir(&mut self, from: Point<f64, Logical>, to: Point<f64, Logical>) {
        let moved = to - from;
        for blot in &mut self.blots {
            let d = blot.pos - to;
            let near = 1. - (d.x * d.x + d.y * d.y) / (STIR_REACH * STIR_REACH);
            if near > 0. {
                blot.velocity += moved.upscale(STIR * near * near);
                blot.aim = blot.axis();
            }
        }
    }
}

/// A random number between `from` and `to`.
pub fn between(rng: &mut Rng, from: f64, to: f64) -> f64 {
    from + (to - from) * rng.f64()
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    fn size() -> Size<f64, Logical> {
        Size::from((2000., 200.))
    }

    fn blot(x: f64, distance: f64) -> Blot {
        let pigment = Pigment {
            pitch: 0.,
            heat: 0.,
        };
        let right = Point::from((1., 0.));
        Blot::pushed(
            Point::from((x, 100.)),
            right,
            distance,
            20.,
            1.3,
            pigment,
            0.,
        )
    }

    fn canvas(w: f64) -> Visible {
        Visible::new(Rectangle::from_size(Size::from((w, 200.))), [])
    }

    fn pool(blots: &[Blot]) -> Pool {
        Pool {
            blots: blots.to_vec(),
        }
    }

    #[test]
    fn paint_glides_spreads_and_dries_without_a_jump() {
        let canvas = canvas(1000.);
        let mut pool = pool(&[blot(100., 100.)]);
        let mut last = pool.blots()[0];
        let mut time = 0.;
        while !pool.is_empty() {
            pool.advance(1. / 24., &canvas, size(), None);
            time += 1. / 24.;
            assert!(time < 10., "paint must dry");
            if let [now] = pool.blots() {
                assert!(now.pos.x > last.pos.x && now.radius > last.radius);
                assert!(now.thickness < last.thickness && now.speed() < last.speed());
                // It stays a film that can be seen until it's dry.
                assert!(now.thickness > f64::from(THIN));
                assert!(last.wetness() - now.wetness() < 0.1);
                last = *now;
            }
        }
        assert!(last.wetness() < 0.05);
        assert!(last.pos.x > 195. && last.pos.x < 200.);
        assert!(time > 1.);
    }

    #[test]
    fn paint_that_goes_far_takes_longer_and_leaves_a_tail() {
        let canvas = canvas(2000.);
        let mut near = pool(&[blot(100., 100.)]);
        let mut far = pool(&[blot(100., 900.)]);
        let mut most = 0;
        for _ in 0..72 {
            near.advance(1. / 24., &canvas, size(), None);
            far.advance(1. / 24., &canvas, size(), None);
            assert!(near.blots().len() <= 1);
            most = most.max(far.blots().len());
        }
        assert!(near.is_empty());
        assert!(most > 8);
        let head = far.blots()[0];
        assert!(head.pos.x > 700.);
        assert!(far.blots()[1..].iter().all(|bit| bit.radius < head.radius));

        for _ in 0..240 {
            far.advance(1. / 24., &canvas, size(), None);
        }
        assert!(far.is_empty());
    }

    #[test]
    fn the_frame_rate_does_not_change_where_paint_goes() {
        let canvas = canvas(1000.);
        let end = |steps: u32| {
            let mut pool = pool(&[blot(100., 100.)]);
            for _ in 0..steps {
                pool.advance(0.5 / f64::from(steps), &canvas, size(), None);
            }
            pool.blots()[0]
        };
        let (a, b) = (end(5), end(60));
        assert!((a.pos.x - b.pos.x).abs() < 0.01);
        assert!((a.thickness - b.thickness).abs() < 0.01);
        assert!((a.wetness() - b.wetness()).abs() < 0.01);
    }

    #[test]
    fn paint_runs_along_the_strokes_of_the_canvas() {
        // They all go down.
        let heights: Vec<_> = (0..100 * 10)
            .map(|i| ((i % 100) as f32 * 1.5).sin() * 0.5 + 0.5)
            .collect();
        let grooves = Grooves::from_heights(100, &heights);
        let mut turned = blot(100., 100.);
        turned.velocity.y = 10.;
        let mut pool = pool(&[turned]);
        let speed = turned.speed();
        pool.advance(0.0001, &canvas(1000.), size(), Some((&grooves, 1.)));
        assert!((pool.blots()[0].speed() - speed).abs() < 1.);
        for _ in 0..12 {
            pool.advance(1. / 24., &canvas(1000.), size(), Some((&grooves, 1.)));
        }
        let velocity = pool.blots()[0].velocity;
        assert!(velocity.y > velocity.x * 0.5 && velocity.x > 0.);
    }

    #[test]
    fn paint_is_drawn_within_its_bounds() {
        let mut slanted = blot(100., 900.).in_lane();
        slanted.velocity = Point::from((slanted.speed() * 0.6, slanted.speed() * -0.8));
        let bounds = slanted.bounds();
        let (axis, across) = (slanted.axis(), Point::from((0.8, 0.6)));
        let (mut nearest, count) = (f64::MAX, 360);
        for i in 0..count {
            let (sin, cos) = (f64::from(i) / f64::from(count) * TAU).sin_cos();
            let reach = slanted.radius * REACH;
            let edge = slanted.pos
                + axis.upscale(cos * reach * slanted.stretch())
                + across.upscale(sin * reach);
            let to_side = [
                edge.x - bounds.loc.x,
                bounds.loc.x + bounds.size.w - edge.x,
                edge.y - bounds.loc.y,
                bounds.loc.y + bounds.size.h - edge.y,
            ];
            nearest = to_side.into_iter().fold(nearest, f64::min);
        }
        assert!((nearest - CREEP).abs() < 0.1);
        assert!(slanted.area().contains_rect(bounds));
        assert!(bounds.size.w < slanted.area().size.w * 0.8);
    }

    #[test]
    fn unseen_paint_is_let_go() {
        let mut pool = pool(&[blot(100., 0.), blot(600., 0.)]);
        pool.advance(0.01, &canvas(300.), size(), None);
        assert_eq!(pool.blots().len(), 1);
        pool.advance(0.01, &Visible::default(), size(), None);
        assert!(pool.is_empty());
    }

    #[test]
    fn a_full_pool_dries_faster_and_never_drops_paint() {
        let life = |count: usize| {
            let mut pool = pool(&vec![blot(100., 50.); count]);
            pool.add(blot(100., 50.));
            assert_eq!(pool.blots().len(), (count + 1).min(MAX_BLOTS));
            let mut steps = 0;
            while !pool.is_empty() {
                pool.advance(1. / 24., &canvas(1000.), size(), None);
                steps += 1;
            }
            steps
        };
        assert!(life(MAX_BLOTS) * 2 < life(1));
    }

    #[test]
    fn a_long_pause_leaves_nothing() {
        let mut pool = pool(&[blot(100., 900.)]);
        pool.advance(1e9, &canvas(2000.), size(), None);
        assert!(pool.is_empty());
    }

    #[test]
    fn the_pointer_drags_only_what_is_near() {
        let mut pool = pool(&[blot(100., 0.), blot(400., 0.)]);
        pool.stir(Point::from((80., 100.)), Point::from((100., 100.)));
        assert!(pool.blots()[0].velocity.x > 0.);
        assert_eq!(pool.blots()[1].velocity.x, 0.);
    }
}

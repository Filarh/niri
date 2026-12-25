//! Wet paint: blots that glide, spread, thin out and dry. Pure: time and randomness come in from the
//! caller.

use fastrand::Rng;
use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::utils::visible::Visible;

/// Thickness below which paint doesn't cover the canvas anymore.
pub const THIN: f32 = 0.2;

/// How far a blot reaches with its lobes, relative to its radius. Matches `ink_blot.frag`.
pub const REACH: f64 = 1.6;

/// How far paint creeps along the grain of the canvas, in logical pixels.
pub const CREEP: f64 = 10.;

/// Slows gliding paint down, per second.
pub const DRAG: f64 = 3.2;
/// Growth of the area of a blot per second, relative to its first area.
const SPREAD: f64 = 1.9;
/// Paint that the canvas soaks up, per second.
const DRYING: f64 = 0.45;
/// Most blots at once.
const MAX_BLOTS: usize = 160;
/// How far around it the pointer drags wet paint along, in logical pixels.
const STIR_REACH: f64 = 70.;
/// How much of the speed of the pointer paint takes.
const STIR: f64 = 2.2;
/// Speed at which a blot is stretched to twice its length, in logical pixels per second.
const STRETCH_SPEED: f64 = 420.;

/// Radius from which on a blot is as uneven as it gets, in logical pixels.
const UNEVEN_FROM: f64 = 26.;

/// A blot of wet paint, in logical pixels and seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blot {
    pub pos: Point<f64, Logical>,
    pub velocity: Point<f64, Logical>,
    pub radius: f64,
    pub thickness: f64,
    pub color: [f32; 3],
    /// Picks the shape.
    pub seed: f32,
    first_radius: f64,
}

impl Blot {
    pub fn new(
        pos: Point<f64, Logical>,
        velocity: Point<f64, Logical>,
        radius: f64,
        thickness: f64,
        color: [f32; 3],
        seed: f32,
    ) -> Self {
        Self {
            pos,
            velocity,
            radius,
            thickness,
            color,
            seed,
            first_radius: radius,
        }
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
        1. + (self.speed() / STRETCH_SPEED).min(1.5)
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

    fn advance(&mut self, dt: f64) {
        // Exact for any step, so that the paint moves alike at any frame rate.
        let slowed = (-DRAG * dt).exp();
        self.pos += self.velocity.upscale((1. - slowed) / DRAG);
        self.velocity = self.velocity.upscale(slowed);

        // The same paint over a bigger area is thinner.
        let area = self.radius * self.radius;
        let grown = area + SPREAD * dt * self.first_radius * self.first_radius;
        self.radius = grown.sqrt();
        self.thickness *= area / grown * (-DRYING * dt).exp();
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

    pub fn clear(&mut self) {
        self.blots.clear();
    }

    /// Adds a blot; a full pool gives up its thinnest one.
    pub fn add(&mut self, blot: Blot) {
        if self.blots.len() < MAX_BLOTS {
            self.blots.push(blot);
            return;
        }
        let thinnest = self
            .blots
            .iter_mut()
            .min_by(|a, b| a.thickness.total_cmp(&b.thickness));
        if let Some(thinnest) = thinnest {
            *thinnest = blot;
        }
    }

    /// Advances the paint by `dt` seconds, and lets go of what can't be seen anymore: what has
    /// thinned out, and what has gone where `canvas` isn't visible.
    pub fn advance(&mut self, dt: f64, canvas: &Visible) {
        self.blots.retain_mut(|blot| {
            blot.advance(dt);
            blot.thickness > f64::from(THIN) && canvas.overlaps(blot.area())
        });
    }

    /// Drags wet paint along with something that moved from `from` to `to`.
    pub fn stir(&mut self, from: Point<f64, Logical>, to: Point<f64, Logical>) {
        let moved = to - from;
        for blot in &mut self.blots {
            let d = blot.pos - to;
            let near = 1. - (d.x * d.x + d.y * d.y) / (STIR_REACH * STIR_REACH);
            if near > 0. {
                blot.velocity += moved.upscale(STIR * near * near);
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
    use super::*;

    fn blot(x: f64, vx: f64) -> Blot {
        Blot::new(
            Point::from((x, 100.)),
            Point::from((vx, 0.)),
            20.,
            1.3,
            [1.; 3],
            0.,
        )
    }

    fn canvas(w: f64) -> Visible {
        Visible::new(Rectangle::from_size(Size::from((w, 200.))), [])
    }

    #[test]
    fn paint_glides_spreads_thins_out_and_is_gone() {
        let canvas = canvas(1000.);
        let mut pool = Pool::default();
        pool.add(blot(100., 640.));
        let mut last = pool.blots()[0];
        let mut time = 0.;
        while !pool.is_empty() {
            pool.advance(1. / 30., &canvas);
            time += 1. / 30.;
            assert!(time < 5., "paint must dry");
            if let [now] = pool.blots() {
                assert!(now.pos.x > last.pos.x && now.radius > last.radius);
                assert!(now.thickness < last.thickness && now.speed() < last.speed());
                last = *now;
            }
        }
        // Drag stops it within speed / DRAG.
        assert!(last.pos.x < 100. + 640. / DRAG);
        assert!(time > 0.5);
    }

    #[test]
    fn the_frame_rate_does_not_change_where_paint_goes() {
        let canvas = canvas(1000.);
        let end = |steps: u32| {
            let mut pool = Pool::default();
            pool.add(blot(100., 300.));
            for _ in 0..steps {
                pool.advance(0.5 / f64::from(steps), &canvas);
            }
            pool.blots()[0]
        };
        let (a, b) = (end(5), end(60));
        assert!((a.pos.x - b.pos.x).abs() < 0.01);
        assert!((a.thickness - b.thickness).abs() < 0.01);
    }

    #[test]
    fn unseen_paint_is_let_go() {
        let mut pool = Pool::default();
        pool.add(blot(100., 0.));
        pool.add(blot(600., 0.));
        pool.advance(0.01, &canvas(300.));
        assert_eq!(pool.blots().len(), 1);
        pool.advance(0.01, &Visible::default());
        assert!(pool.is_empty());
    }

    #[test]
    fn a_full_pool_replaces_the_thinnest() {
        let mut pool = Pool::default();
        let mut thin = blot(0., 0.);
        thin.thickness = 0.3;
        pool.add(thin);
        for _ in 0..MAX_BLOTS {
            pool.add(blot(50., 0.));
        }
        assert_eq!(pool.blots().len(), MAX_BLOTS);
        assert!(pool.blots().iter().all(|b| b.thickness > 1.));
    }

    #[test]
    fn the_pointer_drags_only_what_is_near() {
        let mut pool = Pool::default();
        pool.add(blot(100., 0.));
        pool.add(blot(400., 0.));
        pool.stir(Point::from((80., 100.)), Point::from((100., 100.)));
        assert!(pool.blots()[0].velocity.x > 0.);
        assert_eq!(pool.blots()[1].velocity.x, 0.);
    }
}

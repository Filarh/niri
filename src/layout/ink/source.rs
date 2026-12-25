//! Where wet paint comes from: the outline of a window that makes sound.

use fastrand::Rng;
use smithay::utils::{Logical, Point, Rectangle};

use super::pool::{between, Blot, Pigment, Pool};
use crate::utils::visible::Visible;

/// Equal stretches of the outline, each with its own sound.
const STRETCHES: usize = 24;
/// Rise of a value that counts as a beat.
const RISE: f32 = 0.12;
/// Fall of a value after which there can be another beat.
const FALL: f32 = 0.06;
/// Rise that makes a beat splash.
const SPLASH: f32 = 0.3;
/// Spills per second out of a stretch at full volume between beats.
const SEEP: f32 = 1.4;
/// Longest time that paint gathers for: after a longer pause there was nothing to hear.
const MAX_GATHER: f64 = 0.25;
/// Value from which on paint runs as far as the canvas can be seen, rather than only so far.
const RUNS_FROM: f64 = 0.55;
/// How far out from the outline the canvas has to be visible for paint to come out there.
const LIP: f64 = 4.;

/// Follows a value and notices its beats. Keeps no time: with no new values, nothing happens.
#[derive(Debug, Default, Clone, Copy)]
struct Beat {
    /// Lowest value since the last fall, or highest value since the last rise.
    extreme: f32,
    up: bool,
}

impl Beat {
    /// Takes the next value; returns how far it rose if that's a beat.
    fn advance(&mut self, value: f32) -> Option<f32> {
        if self.up {
            self.extreme = self.extreme.max(value);
            if value < self.extreme - FALL {
                self.up = false;
                self.extreme = value;
            }
            return None;
        }

        self.extreme = self.extreme.min(value);
        let rise = value - self.extreme;
        if rise <= RISE {
            return None;
        }
        self.up = true;
        self.extreme = value;
        Some(rise)
    }
}

/// How big the blots are and how far they go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Push {
    /// Radius of a full blot.
    pub size: f64,
    /// How far out a sound that isn't loud enough to run pushes the paint at most.
    pub reach: f64,
}

/// How hard a value hits, from 0 to 1. A fast rise adds to a loud value.
fn heat(value: f32, rise: Option<f32>) -> f32 {
    let loud = ((value - 0.45) / 0.55).clamp(0., 1.);
    let fast = ((rise.unwrap_or(0.) - SPLASH) / (1. - SPLASH)).clamp(0., 1.);
    loud * (0.65 + 0.7 * fast).min(1.)
}

/// The latest values of a window.
#[derive(Debug, Clone, Copy)]
pub struct Sound<'a> {
    /// Different for all values received.
    pub serial: u32,
    pub level: f32,
    /// Values in [0, 1] of equal stretches of the outline, see [`on_outline()`]. Without them, all
    /// of it follows `level`.
    pub profile: &'a [f32],
}

/// Everything that a source spills into.
pub struct Spill<'a> {
    pub pool: &'a mut Pool,
    pub rng: &'a mut Rng,
    /// What of the canvas is visible: nothing is spilled elsewhere.
    pub canvas: &'a Visible,
    pub push: Push,
}

/// The sound of one window.
#[derive(Debug, Default)]
pub struct Source {
    /// Serial of the last values that were taken.
    heard: u32,
    beats: [Beat; STRETCHES],
    /// Paint that has gathered in every stretch, up to one spill.
    gathered: [f32; STRETCHES],
}

impl Source {
    /// Whether there are values that weren't taken yet.
    ///
    /// Paint only comes out with new ones: if whatever sends them is gone, the paint dries.
    pub fn has_news(&self, serial: u32) -> bool {
        self.heard != serial
    }

    /// Spills what the sound of the last `dt` seconds brings out from under a window at `window`.
    ///
    /// Nothing comes out if `sound` was already taken.
    pub fn spill(
        &mut self,
        dt: f64,
        window: Rectangle<f64, Logical>,
        sound: Sound,
        to: &mut Spill,
    ) {
        if !self.has_news(sound.serial) {
            return;
        }
        self.heard = sound.serial;

        for i in 0..STRETCHES {
            let value = profile_at(sound.profile, i).unwrap_or(sound.level);
            let rise = self.beats[i].advance(value);
            self.gathered[i] += value * value * SEEP * dt.min(MAX_GATHER) as f32;

            if rise.is_none() && self.gathered[i] < 1. {
                continue;
            }
            self.gathered[i] = to.rng.f32() * 0.5;

            let along = (i as f64 + to.rng.f64()) / STRETCHES as f64;
            let Some((edge, out)) = opening(window, along, to.canvas) else {
                continue;
            };

            // The bass is at the bottom, and comes in bigger blots than the highs at the top.
            let pitch = 1. - (2. * along - 1.).abs() as f32;
            let pigment = Pigment {
                pitch,
                heat: heat(value, rise),
            };
            to.blot(edge, out, pigment, f64::from(value));
            if rise.is_some_and(|rise| rise > SPLASH) {
                to.splash(edge, out, pigment, f64::from(value));
            }
        }
    }
}

impl Spill<'_> {
    fn blot(
        &mut self,
        edge: Point<f64, Logical>,
        out: Point<f64, Logical>,
        pigment: Pigment,
        strength: f64,
    ) {
        let varied = between(self.rng, 0.6, 1.25);
        let radius = self.push.size
            * varied
            * (0.45 + 0.75 * strength)
            * (1.35 - 0.7 * f64::from(pigment.pitch));
        let near = self.push.reach * strength * strength * between(self.rng, 0.2, 0.9);
        let thickness = 0.75 + 0.95 * strength;
        // Comes out from under the window.
        let pos = edge - out.upscale(radius * 0.4);
        self.run(
            pos, edge, out, 0.9, near, radius, thickness, pigment, strength,
        );
    }

    /// Droplets that a hard beat throws far out, the smaller the farther.
    fn splash(
        &mut self,
        edge: Point<f64, Logical>,
        out: Point<f64, Logical>,
        pigment: Pigment,
        strength: f64,
    ) {
        // One direction for all of them, more or less.
        let out = turned(out, between(self.rng, -0.6, 0.6));
        for _ in 0..3 + (strength * 6.) as usize {
            let small = self.rng.f64();
            let radius = self.push.size * (0.30 - 0.22 * small.sqrt());
            let near =
                self.push.reach * strength * (0.35 + 0.65 * small) * between(self.rng, 0.6, 1.2);
            let thickness = between(self.rng, 1.1, 1.9);
            self.run(
                edge, edge, out, 0.45, near, radius, thickness, pigment, strength,
            );
        }
    }

    /// Pushes paint out at the outline, up to `spread` to the side of `out`: by `near`, or, if it's
    /// strong, for as far as it can be seen.
    #[allow(clippy::too_many_arguments)]
    fn run(
        &mut self,
        pos: Point<f64, Logical>,
        edge: Point<f64, Logical>,
        out: Point<f64, Logical>,
        spread: f64,
        near: f64,
        radius: f64,
        thickness: f64,
        pigment: Pigment,
        strength: f64,
    ) {
        let from = edge + out.upscale(LIP);
        let strong = ((strength - RUNS_FROM) / (1. - RUNS_FROM)).clamp(0., 1.);
        // Strong paint finds its way: it looks around for where there's room.
        let looks = 1 + (strong * 3.) as usize;
        let (mut direction, mut room) = (out, 0.);
        for _ in 0..looks {
            let try_direction = turned(out, between(self.rng, -spread, spread));
            let try_room = self.canvas.run(from, try_direction);
            if try_room >= room {
                (direction, room) = (try_direction, try_room);
            }
        }

        // All the way until none of it can be seen anymore, but no farther.
        let gone = room + radius * 2.;
        let far = gone * between(self.rng, 0.35, 1.);
        let heat = 1. + 0.4 * f64::from(pigment.heat);
        let distance = (near * heat + (far - near).max(0.) * strong).min(gone);
        self.pool.add(Blot::pushed(
            pos,
            direction,
            distance,
            radius,
            thickness,
            pigment,
            self.rng.f32() * 64.,
        ));
    }
}

fn turned(v: Point<f64, Logical>, angle: f64) -> Point<f64, Logical> {
    let (sin, cos) = angle.sin_cos();
    Point::from((v.x * cos - v.y * sin, v.x * sin + v.y * cos))
}

/// Resamples a profile of any length around the closed outline.
fn profile_at(profile: &[f32], stretch: usize) -> Option<f32> {
    let n = profile.len();
    if n == 0 {
        return None;
    }
    let pos = (stretch as f32 + 0.5) * n as f32 / STRETCHES as f32 - 0.5;
    let pos = pos.rem_euclid(n as f32);
    let a = pos.floor() as usize % n;
    let t = pos.fract();
    Some(profile[a] * (1. - t) + profile[(a + 1) % n] * t)
}

/// Whether paint can come out from under a window anywhere.
pub fn has_opening(window: Rectangle<f64, Logical>, canvas: &Visible) -> bool {
    (0..STRETCHES).any(|i| opening(window, i as f64 / STRETCHES as f64, canvas).is_some())
}

/// Like [`on_outline()`], if the canvas is visible there.
fn opening(
    window: Rectangle<f64, Logical>,
    along: f64,
    canvas: &Visible,
) -> Option<(Point<f64, Logical>, Point<f64, Logical>)> {
    let (edge, out) = on_outline(window, along);
    canvas
        .contains(edge + out.upscale(LIP))
        .then_some((edge, out))
}

/// The point at a position along the outline in [0, 1), and the direction out of the window there.
///
/// Starts at the bottom center and goes clockwise: 0.25 is on the left side and 0.5 at the top.
fn on_outline(
    window: Rectangle<f64, Logical>,
    along: f64,
) -> (Point<f64, Logical>, Point<f64, Logical>) {
    let (w, h) = (window.size.w, window.size.h);
    let mut s = along.rem_euclid(1.) * 2. * (w + h);
    let sides = [
        // Length, start, direction, out.
        (w / 2., (w / 2., h), (-1., 0.), (0., 1.)),
        (h, (0., h), (0., -1.), (-1., 0.)),
        (w, (0., 0.), (1., 0.), (0., -1.)),
        (h, (w, 0.), (0., 1.), (1., 0.)),
        (w / 2., (w, h), (-1., 0.), (0., 1.)),
    ];
    let mut side = sides[0];
    for next in sides {
        side = next;
        if s < side.0 {
            break;
        }
        s -= side.0;
    }
    let (_, start, direction, out) = side;
    let pos = Point::from(start) + Point::from(direction).upscale(s);
    (window.loc + pos, Point::from(out))
}

#[cfg(test)]
mod tests {
    use smithay::utils::Size;

    #[test]
    fn a_window_that_fills_the_view_has_no_opening() {
        let view = Rectangle::from_size(Size::from((1000., 600.)));
        let canvas = Visible::new(view, []);
        assert!(!has_opening(view, &canvas));
        let window = Rectangle::new(Point::from((0., 40.)), Size::from((1000., 560.)));
        assert!(has_opening(window, &canvas));
    }

    use super::*;

    fn window() -> Rectangle<f64, Logical> {
        Rectangle::new(Point::from((100., 100.)), Size::from((400., 200.)))
    }

    fn push() -> Push {
        Push {
            size: 30.,
            reach: 200.,
        }
    }

    fn play(source: &mut Source, canvas: &Visible, levels: &[f32]) -> Pool {
        let mut pool = Pool::default();
        let mut rng = Rng::with_seed(1);
        for (i, level) in levels.iter().enumerate() {
            let mut to = Spill {
                pool: &mut pool,
                rng: &mut rng,
                canvas,
                push: push(),
            };
            let sound = Sound {
                serial: i as u32 + 1,
                level: *level,
                profile: &[],
            };
            source.spill(1. / 30., window(), sound, &mut to);
            // The same values again bring out nothing more.
            let blots = to.pool.blots().len();
            source.spill(1000., window(), sound, &mut to);
            assert_eq!(to.pool.blots().len(), blots);
        }
        pool
    }

    fn open_canvas() -> Visible {
        Visible::new(Rectangle::from_size(Size::from((600., 400.))), [window()])
    }

    #[test]
    fn the_outline_goes_clockwise_from_the_bottom() {
        for (along, pos, out) in [
            (0., (300., 300.), (0., 1.)),
            (0.25, (100., 200.), (-1., 0.)),
            (0.5, (300., 100.), (0., -1.)),
            (0.75, (500., 200.), (1., 0.)),
            (0.999999, (300., 300.), (0., 1.)),
        ] {
            let (p, o) = on_outline(window(), along);
            assert!((p.x - pos.0).abs() < 0.01 && (p.y - pos.1).abs() < 0.01);
            assert_eq!(o, Point::from(out));
        }
    }

    #[test]
    fn a_beat_is_noticed_once() {
        let mut beat = Beat::default();
        assert_eq!(beat.advance(0.8), Some(0.8));
        for value in [0.8, 0.85, 0.82, 0.6, 0.4, 0.45] {
            assert_eq!(beat.advance(value), None);
        }
        assert!(beat.advance(0.9).is_some());
    }

    #[test]
    fn silence_spills_nothing_and_beats_do() {
        let canvas = open_canvas();
        assert!(play(&mut Source::default(), &canvas, &[0.; 60]).is_empty());

        let soft = play(&mut Source::default(), &canvas, &[0.2]);
        let loud = play(&mut Source::default(), &canvas, &[0.9]);
        assert_eq!(soft.blots().len(), STRETCHES);
        // With droplets.
        assert!(loud.blots().len() > STRETCHES * 3);
        assert!(loud.blots()[0].radius > 0.);
    }

    #[test]
    fn nothing_is_spilled_where_it_cannot_be_seen() {
        // The canvas is only visible to the left of the window.
        let view = Rectangle::from_size(Size::from((100., 400.)));
        let pool = play(&mut Source::default(), &Visible::new(view, []), &[0.2]);
        assert!(!pool.is_empty());
        assert!(pool.blots().iter().all(|blot| blot.pos.x < 130.));

        let pool = play(&mut Source::default(), &Visible::default(), &[0.9, 0., 0.9]);
        assert!(pool.is_empty());
    }

    #[test]
    fn loud_paint_runs_as_far_as_it_can_be_seen() {
        // Lots of room to the right, and something opaque right to the left.
        let view = Rectangle::from_size(Size::from((3000., 400.)));
        let left = Rectangle::from_size(Size::from((80., 400.)));
        let canvas = Visible::new(view, [window(), left]);
        let rest = |level| {
            let mut pool = play(&mut Source::default(), &canvas, &[level]);
            let view = Visible::new(view.to_f64(), []);
            for _ in 0..24 * 6 {
                pool.advance(1. / 24., &view, view_size(), None);
            }
            pool.blots()
                .iter()
                .map(|blot| blot.pos.x)
                .fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)))
        };
        let (left, right) = rest(1.);
        assert!(right > 1200., "{right}");
        // No farther than it takes to be gone under it.
        assert!(left > -100., "{left}");
    }

    fn view_size() -> Size<f64, Logical> {
        Size::from((3000., 400.))
    }

    #[test]
    fn hard_and_fast_beats_are_the_hottest() {
        assert_eq!(heat(0.3, Some(0.3)), 0.);
        assert!(heat(1., None) < 0.7);
        assert!(heat(1., Some(1.)) > 0.95);
        assert!(heat(0.9, Some(0.9)) > heat(0.9, Some(0.4)));
    }

    #[test]
    fn a_profile_of_any_length_wraps_around() {
        assert_eq!(profile_at(&[], 3), None);
        assert_eq!(profile_at(&[0.5], 3), Some(0.5));
        let mut profile = [0.; STRETCHES];
        profile[7] = 1.;
        assert_eq!(profile_at(&profile, 7), Some(1.));
        assert_eq!(profile_at(&profile, 8), Some(0.));
    }
}

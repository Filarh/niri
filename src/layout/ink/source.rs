//! Where wet paint comes from: the outline of a window that makes sound.

use fastrand::Rng;
use smithay::utils::{Logical, Point, Rectangle};

use super::outlet::{opening, Outlet, Way, LIP};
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

/// Size of blots in a lane: with all of the sound on one side, they'd cover each other otherwise.
const LANE_SIZE: f64 = 0.42;
/// How far to the side of their lane they go, in radians.
const LANE_SPREAD: f64 = 0.3;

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
    /// How far out paint gets at most.
    pub farthest: f64,
    /// How much paint there is, 1 for the usual.
    pub amount: f64,
}

/// Where the sound of a window comes out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Follow the room next to the window, see [`Outlet`], rather than always go around it.
    pub by_room: bool,
    /// Have the highs where the bass is otherwise.
    pub flipped: bool,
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
    /// Values in [0, 1] of equal stretches of the outline, clockwise from the bottom center: the bass
    /// is there and the highs at the top. Without them, all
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
    pub placement: Placement,
    /// Whether every pitch has a lane of its own next to the others, with finer and faster paint.
    pub lanes: bool,
}

/// The sound of one window.
#[derive(Debug, Default)]
pub struct Source {
    /// Serial of the last values that were taken.
    heard: u32,
    beats: [Beat; STRETCHES],
    /// Paint that has gathered in every stretch, up to one spill.
    gathered: [f32; STRETCHES],
    outlet: Outlet,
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

        let way = if to.placement.by_room {
            self.outlet.find(window, to.canvas)
        } else {
            Way::Around
        };
        // The two halves of the outline have the same sounds, so one is enough for a path.
        let stretches = match way {
            Way::Around => STRETCHES,
            Way::Along(_) => STRETCHES / 2,
        };
        to.lanes = matches!(way, Way::Along(_));
        let amount = to.push.amount as f32;

        for i in 0..stretches {
            let value = |i| profile_at(sound.profile, i).unwrap_or(sound.level);
            let value = match way {
                Way::Around => value(i),
                Way::Along(_) => value(i).max(value(STRETCHES - 1 - i)),
            };
            let rise = self.beats[i].advance(value);
            self.gathered[i] += value * value * SEEP * amount * dt.min(MAX_GATHER) as f32;

            if rise.is_none() && self.gathered[i] < 1. {
                continue;
            }
            self.gathered[i] = to.rng.f32() * 0.5;

            let along = (i as f64 + to.rng.f64()) / STRETCHES as f64;
            let place = match &way {
                Way::Around if to.placement.flipped => opening(window, 0.5 - along, to.canvas),
                Way::Around => opening(window, along, to.canvas),
                Way::Along(places) => {
                    let highs = if to.placement.flipped {
                        1. - along * 2.
                    } else {
                        along * 2.
                    };
                    places.get((highs * places.len() as f64) as usize).copied()
                }
            };
            let Some((edge, out)) = place else {
                continue;
            };

            // The bass comes in bigger blots than the highs.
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
    /// Radius of a full blot.
    fn size(&self) -> f64 {
        let lane = if self.lanes { LANE_SIZE } else { 1. };
        self.push.size * self.push.amount.sqrt() * lane
    }

    fn blot(
        &mut self,
        edge: Point<f64, Logical>,
        out: Point<f64, Logical>,
        pigment: Pigment,
        strength: f64,
    ) {
        let varied = between(self.rng, 0.6, 1.25);
        let radius = self.size()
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
            let radius = self.size() * (0.30 - 0.22 * small.sqrt());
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
        let spread = if self.lanes {
            spread.min(LANE_SPREAD)
        } else {
            spread
        };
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
        let distance = (near * heat + (far - near).max(0.) * strong)
            .min(gone)
            .min(self.push.farthest);
        let blot = Blot::pushed(
            pos,
            direction,
            distance,
            radius,
            thickness,
            pigment,
            self.rng.f32() * 64.,
        );
        self.pool
            .add(if self.lanes { blot.in_lane() } else { blot });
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

#[cfg(test)]
mod tests {
    use smithay::utils::Size;

    use super::*;

    fn window() -> Rectangle<f64, Logical> {
        Rectangle::new(Point::from((100., 100.)), Size::from((400., 200.)))
    }

    fn push() -> Push {
        Push {
            size: 30.,
            reach: 200.,
            farthest: f64::MAX,
            amount: 1.,
        }
    }

    const AROUND: Placement = Placement {
        by_room: false,
        flipped: false,
    };

    fn play(source: &mut Source, canvas: &Visible, levels: &[f32]) -> Pool {
        play_as(source, canvas, levels, push(), AROUND)
    }

    fn play_as(
        source: &mut Source,
        canvas: &Visible,
        levels: &[f32],
        push: Push,
        placement: Placement,
    ) -> Pool {
        let mut pool = Pool::default();
        let mut rng = Rng::with_seed(1);
        for (i, level) in levels.iter().enumerate() {
            let mut to = Spill {
                pool: &mut pool,
                rng: &mut rng,
                canvas,
                push,
                placement,
                lanes: false,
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

    #[test]
    fn paint_goes_no_farther_than_it_may() {
        let view = Visible::new(Rectangle::from_size(view_size()), []);
        let push = Push {
            farthest: 150.,
            ..push()
        };
        let mut pool = play_as(&mut Source::default(), &view, &[1.], push, AROUND);
        for _ in 0..24 * 20 {
            pool.advance(1. / 24., &view, view_size(), None);
            for blot in pool.blots() {
                assert!(blot.pos.x < 500. + 151. && blot.pos.y < 300. + 151.);
            }
        }
    }

    #[test]
    fn more_paint_makes_bigger_blots() {
        let biggest = |amount| {
            let push = Push { amount, ..push() };
            let pool = play_as(&mut Source::default(), &open_canvas(), &[0.4], push, AROUND);
            pool.blots().iter().map(|b| b.radius).fold(0., f64::max)
        };
        assert!((biggest(4.) / biggest(1.) - 2.).abs() < 1e-6);
    }

    #[test]
    fn the_whole_spectrum_comes_out_of_the_side_with_room() {
        // Room only to the left.
        let view = Rectangle::from_size(Size::from((510., 310.)));
        let above = Rectangle::from_size(Size::from((510., 95.)));
        let canvas = Visible::new(view, [window(), above]);
        for flipped in [false, true] {
            let placement = Placement {
                by_room: true,
                flipped,
            };
            let mut source = Source::default();
            let pool = play_as(&mut source, &canvas, &[0.2], push(), placement);
            assert_eq!(pool.blots().len(), STRETCHES / 2);
            for blot in pool.blots() {
                // From under the left side.
                assert!((blot.pos.x - 100.).abs() < 30., "{blot:?}");
                let up = (300. - blot.pos.y) / 200.;
                let pitch = f64::from(blot.pigment.pitch);
                let expected = if flipped { 1. - pitch } else { pitch };
                assert!((up - expected).abs() < 0.05, "{blot:?}");
            }
        }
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

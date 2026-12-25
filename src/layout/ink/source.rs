//! Where wet paint comes from: the outline of a window that makes sound. Every note is a spring
//! for as long as it holds on, that turns into a whirl next to the window, and every hit is a gush.

use niri_ipc::LevelNote;
use smithay::utils::{Logical, Point, Rectangle};

use super::film::{Film, Pigment, Pour, Whirl, DRAG, FASTEST};
use super::outlet::{opening, Outlet, Place, Way, LIP};
use crate::utils::visible::Visible;

/// Notes at the start and at the end of the outline, in semitones: a low bass, and a tune.
const LOWEST: f64 = 33.;
const HIGHEST: f64 = 88.;
/// Where hits come out: low, middle and high.
const HIT_PLACES: [f64; HITS] = [0.06, 0.45, 0.92];
/// How many kinds of hits there are.
pub const HITS: usize = 3;

/// Size of a spring and of a gush, relative to a full blot.
const SPRING: f64 = 0.5;
const GUSH: f64 = 0.75;
/// How thick a gush is, times how hard the hit was.
const GUSHES: f64 = 4.;
/// How much faster it comes out than it would have to on its own: it loses speed as it spreads.
const RUSHES: f64 = 1.8;
/// Strength from which on paint runs as far as the canvas can be seen, rather than only so far.
const RUNS_FROM: f64 = 0.35;
/// Room below which paint goes along a gap rather than out, relative to a full blot.
const NARROW: f64 = 2.2;
/// How far to the side a spring goes for every semitone that the note bends, in logical pixels.
const BENDS: f64 = 14.;
/// Most of that.
const BENDS_MOST: f64 = 26.;
/// How fast the pitch that it bends from follows, per second.
const SETTLES: f64 = 2.5;
/// How long a note holds on until it whirls, in seconds.
const WHIRLS: f64 = 0.3;
/// How fast a whirl turns, in logical pixels per second.
const TURNS: f64 = 110.;
/// How long without news a sound is over: whatever sends them is gone, in seconds.
const STALE: f64 = 0.35;
/// How fast the push follows the sound, per second.
const PUSHES: f64 = 12.;

/// How big and how far paint comes out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measure {
    /// Radius of a full blot.
    pub size: f64,
    /// How far out a sound that isn't loud enough to run pushes the paint at most.
    pub reach: f64,
    /// How far out paint gets at most.
    pub farthest: f64,
    /// How much paint there is, 1 for the usual.
    pub amount: f64,
    /// How fast time goes by for the paint, but not for the sound.
    pub speed: f64,
}

/// Where the sound of a window comes out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Follow the room next to the window, see [`Outlet`], rather than always go around it.
    pub by_room: bool,
    /// Have the highs where the bass is otherwise.
    pub flipped: bool,
}

/// A kind of hit.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Hit {
    /// How many there were so far.
    pub count: u32,
    /// How hard the last one was, from 0 to 1.
    pub strength: f64,
}

/// What a window sounds like now.
#[derive(Debug, Clone, Copy)]
pub struct Sound<'a> {
    /// Different every time that there's news.
    pub serial: u32,
    pub notes: &'a [LevelNote],
    /// Low, middle and high.
    pub hits: [Hit; HITS],
}

/// What a source spills into.
pub struct Spill<'a> {
    pub film: &'a mut Film,
    /// What of the canvas is visible: nothing is spilled elsewhere.
    pub canvas: &'a Visible,
    pub measure: Measure,
    pub placement: Placement,
    /// How many hits there were: they take turns.
    pub gushes: &'a mut u32,
}

/// Which way paint goes from where it comes out.
#[derive(Debug, Clone, Copy)]
struct Exit {
    direction: Point<f64, Logical>,
    /// How far that can be seen.
    room: f64,
    /// Whether it's along a gap.
    is_gap: bool,
}

/// Where a note comes out.
#[derive(Debug, Clone, Copy)]
struct Spring {
    note: u32,
    place: Place,
    /// Place in the outline from the bass to the highs.
    along: f64,
    exit: Exit,
    held: f64,
    /// Pitch that it bends from.
    center: f64,
    strength: f64,
}

/// The sound of one window.
#[derive(Debug, Default)]
pub struct Source {
    /// Serial of the last sound that was taken.
    heard: u32,
    /// How long ago that was, in seconds.
    since: f64,
    springs: Vec<Spring>,
    hits: [u32; HITS],
    outlet: Outlet,
}

impl Source {
    /// Whether there's something to take: news, or a sound that goes on.
    pub fn has_news(&self, serial: u32) -> bool {
        self.heard != serial || !self.springs.is_empty()
    }

    /// Spills what the sound of the last `dt` seconds brings out from under a window at `window`.
    pub fn spill(
        &mut self,
        dt: f64,
        window: Rectangle<f64, Logical>,
        sound: Sound,
        to: &mut Spill,
    ) {
        if self.heard == sound.serial {
            self.since += dt;
        } else {
            self.since = 0.;
        }
        self.heard = sound.serial;
        let notes = if self.since > STALE { &[] } else { sound.notes };
        let hits = self.new_hits(sound.hits);

        self.springs
            .retain(|spring| notes.iter().any(|note| note.id == spring.note));
        if notes.is_empty() && hits.iter().all(|hit| *hit <= 0.) {
            return;
        }

        let way = if to.placement.by_room {
            self.outlet.find(window, to.canvas)
        } else {
            Way::Around
        };
        for note in notes {
            let known = self.springs.iter().position(|s| s.note == note.id);
            let i = known.or_else(|| {
                self.springs.push(to.spring(note, window, &way)?);
                Some(self.springs.len() - 1)
            });
            if let Some(i) = i {
                to.flow(&mut self.springs[i], note, dt.min(STALE));
            }
        }
        for (strength, along) in hits.into_iter().zip(HIT_PLACES) {
            if strength > 0. {
                to.gush(along, strength, window, &way);
            }
        }
    }

    /// How hard the hits since the last time were.
    fn new_hits(&mut self, hits: [Hit; HITS]) -> [f64; HITS] {
        std::array::from_fn(|i| {
            let before = std::mem::replace(&mut self.hits[i], hits[i].count);
            if before == hits[i].count {
                0.
            } else {
                hits[i].strength
            }
        })
    }
}

/// To the side of a direction.
fn beside(v: Point<f64, Logical>) -> Point<f64, Logical> {
    Point::from((-v.y, v.x))
}

impl Spill<'_> {
    /// Where a sound comes out, from 0 for the bass to 1 for the highs.
    fn place(
        &self,
        along: f64,
        turn: u32,
        window: Rectangle<f64, Logical>,
        way: &Way,
    ) -> Option<Place> {
        let along = if self.placement.flipped {
            1. - along
        } else {
            along
        };
        match way {
            Way::Along(places) => places
                .get(((along * places.len() as f64) as usize).min(places.len().saturating_sub(1)))
                .copied(),
            // The sides take turns.
            Way::Around => {
                let sides = [along * 0.5, 1. - along * 0.5];
                let first = turn as usize % 2;
                opening(window, sides[first], self.canvas)
                    .or_else(|| opening(window, sides[1 - first], self.canvas))
            }
        }
    }

    /// The way out with the most room. In a gap that is too narrow for the paint to go anywhere,
    /// that's along it.
    fn way_out(&self, (edge, out): Place) -> Exit {
        let from = edge + out.upscale(LIP);
        let side = beside(out);
        let widest = |ways: [Point<f64, Logical>; 3], is_gap| {
            let mut best = Exit {
                direction: out,
                room: 0.,
                is_gap,
            };
            for direction in ways {
                let direction = direction.downscale(direction.x.hypot(direction.y));
                let room = self.canvas.run(from, direction);
                // The first one unless it's a lot shorter.
                if room > best.room * 1.3 {
                    best = Exit {
                        direction,
                        room,
                        is_gap,
                    };
                }
            }
            best
        };
        let lean = side.upscale(0.35);
        let exit = widest([out, out + lean, out - lean], false);
        if exit.room > NARROW * self.measure.size {
            exit
        } else {
            widest([side, side.upscale(-1.), out], true)
        }
    }

    /// Whether a sound runs as far as it can be seen: from 0 to 1.
    fn runs(&self, strength: f64) -> f64 {
        ((strength - RUNS_FROM) / (1. - RUNS_FROM)).clamp(0., 1.)
    }

    /// Where paint drains to: off the canvas, unless it isn't let go that far.
    fn drains(&self, exit: &Exit, strength: f64) -> Point<f64, Logical> {
        if self.measure.farthest < exit.room {
            Point::default()
        } else {
            exit.direction.upscale(self.runs(strength).sqrt())
        }
    }

    /// How far a sound gets.
    fn distance(&self, strength: f64, room: f64) -> f64 {
        let near = self.measure.reach * (0.25 + 0.75 * strength);
        // Until none of it can be seen anymore, but no farther.
        let gone = room + 2. * self.measure.size;
        let distance = near + (gone - near).max(0.) * self.runs(strength);
        distance.min(gone).min(self.measure.farthest)
    }

    /// The bass comes in broader strokes than the highs.
    fn radius(&self, size: f64, along: f64) -> f64 {
        self.measure.size * self.measure.amount.sqrt() * size * (1.35 - 0.7 * along)
    }

    fn spring(
        &self,
        note: &LevelNote,
        window: Rectangle<f64, Logical>,
        way: &Way,
    ) -> Option<Spring> {
        let along = ((note.pitch - LOWEST) / (HIGHEST - LOWEST)).clamp(0., 1.);
        let place = self.place(along, note.id, window, way)?;
        Some(Spring {
            note: note.id,
            place,
            along,
            exit: self.way_out(place),
            held: 0.,
            center: note.pitch,
            strength: note.strength,
        })
    }

    /// Lets out what a note brings in `dt` seconds: it's as thick and fast as the note is strong at
    /// every moment, and goes to the side as its pitch does.
    fn flow(&mut self, spring: &mut Spring, note: &LevelNote, dt: f64) {
        spring.held += dt;
        spring.center += (note.pitch - spring.center) * (1. - (-SETTLES * dt).exp());
        spring.strength += (note.strength - spring.strength) * (1. - (-PUSHES * dt).exp());
        let strength = spring.strength;
        let bent = ((note.pitch - spring.center) * BENDS).clamp(-BENDS_MOST, BENDS_MOST);

        let (edge, out) = spring.place;
        let exit = spring.exit;
        let side = beside(exit.direction);
        let radius = self.radius(SPRING, spring.along) * (0.5 + 0.5 * strength);
        let mut speed = (self.distance(strength, exit.room) * DRAG).min(FASTEST);
        let mut direction = exit.direction;
        // It goes by for as long as the note does where there's no room for it to stay.
        let drains = if exit.is_gap {
            self.drains(&exit, strength)
        } else {
            Point::default()
        };
        if spring.held > WHIRLS && !exit.is_gap {
            // It stays there from now on, and goes around for as long as the note does.
            let size = self.radius(1., spring.along) * (0.7 + 0.9 * strength);
            let spin = if spring.note % 2 == 0 { 1. } else { -1. };
            let whirl = Whirl {
                center: edge + exit.direction.upscale(size) + side.upscale(bent),
                radius: size * 1.25,
                speed: TURNS * spin * (0.6 + 0.8 * strength),
            };
            self.film.whirl(dt * self.measure.speed, &whirl);
            speed = TURNS * (0.6 + 0.8 * strength);
            direction = side.upscale(-spin);
        }
        self.film.pour(&Pour {
            pos: edge + out.upscale(radius * 0.4) + side.upscale(bent),
            radius,
            velocity: direction.upscale(speed) + side.upscale(bent * 4.),
            drains,
            thickness: self.measure.amount.min(1.) * (0.5 + 1.1 * strength),
            pigment: Pigment {
                pitch: spring.along as f32,
                heat: ((strength - 0.4) * 1.1).clamp(0., 0.62) as f32,
            },
        });
    }

    /// Lets out all that a hit brings at once.
    fn gush(&mut self, along: f64, strength: f64, window: Rectangle<f64, Logical>, way: &Way) {
        *self.gushes = self.gushes.wrapping_add(1);
        let Some(place) = self.place(along, *self.gushes, window, way) else {
            return;
        };
        let exit = self.way_out(place);
        let radius = self.radius(GUSH, along) * (0.5 + 0.5 * strength);
        let distance = self.distance(strength, exit.room);
        self.film.pour(&Pour {
            pos: place.0 + place.1.upscale(radius * 0.5),
            radius,
            velocity: exit
                .direction
                .upscale((distance * DRAG * RUSHES).min(FASTEST)),
            drains: self.drains(&exit, strength),
            thickness: GUSHES * strength,
            pigment: Pigment {
                pitch: along as f32,
                heat: (0.35 + 0.65 * strength) as f32,
            },
        });
    }
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;

//! Which part of the outline of a window paint comes out of.
//!
//! That's up to the room next to it rather than to where it is: every side is as good as the canvas
//! that can be seen from it, whether it's the edge of the screen or another window that ends it. A
//! window with room all around, or on two opposite sides, wears its sound around it. Otherwise all
//! of the sound comes out of the one side with room, or of the two that meet at a corner, from the
//! bass at the bottom (or the left) to the highs at the top (or the right).

use smithay::utils::{Logical, Point, Rectangle};

use crate::utils::visible::Visible;

/// How far out from the outline the canvas has to be visible for paint to come out there.
pub const LIP: f64 = 4.;
/// Places along a side where the room is measured.
const PROBES: usize = 8;
/// Places along a path, of which those with an opening are used.
const PLACES: usize = 32;
/// Room of a side compared to the best one from which on paint comes out there.
const OPENS: f64 = 0.24;
/// Room below which it doesn't anymore, so that a window that moves a bit doesn't flip.
const CLOSES: f64 = 0.14;

/// A place on the outline, and the direction out of the window there.
pub type Place = (Point<f64, Logical>, Point<f64, Logical>);

#[derive(Debug, Clone, Copy)]
enum Side {
    Bottom,
    Left,
    Top,
    Right,
}

impl Side {
    const ALL: [Self; 4] = [Self::Bottom, Self::Left, Self::Top, Self::Right];

    /// Where it starts and ends, as in [`on_outline()`].
    fn along(self, window: Rectangle<f64, Logical>) -> (f64, f64) {
        let (w, h) = (window.size.w, window.size.h);
        let around = 2. * (w + h);
        let (from, to) = match self {
            Self::Bottom => (-w / 2., w / 2.),
            Self::Left => (w / 2., w / 2. + h),
            Self::Top => (w / 2. + h, w * 1.5 + h),
            Self::Right => (w * 1.5 + h, w * 1.5 + h * 2.),
        };
        (from / around, to / around)
    }

    /// The canvas that can be seen from it: how far, times how long it is.
    fn room(self, window: Rectangle<f64, Logical>, canvas: &Visible) -> f64 {
        let (from, to) = self.along(window);
        let length = (to - from) * 2. * (window.size.w + window.size.h);
        let sum: f64 = (0..PROBES)
            .map(|i| {
                let (edge, out) =
                    on_outline(window, mix(from, to, (i as f64 + 0.5) / PROBES as f64));
                canvas.run(edge + out.upscale(LIP), out)
            })
            .sum();
        sum / PROBES as f64 * length
    }
}

/// Remembers which sides of a window are open.
#[derive(Debug, Default, Clone, Copy)]
pub struct Outlet {
    open: [bool; 4],
}

/// Where the sound comes out.
#[derive(Debug, Clone, PartialEq)]
pub enum Way {
    /// All around, as the profile goes.
    Around,
    /// At these places, from the bass to the highs.
    Along(Vec<Place>),
}

impl Outlet {
    /// Finds the way out of a window that's at `window` now.
    pub fn find(&mut self, window: Rectangle<f64, Logical>, canvas: &Visible) -> Way {
        let room = Side::ALL.map(|side| side.room(window, canvas));
        let best = room.iter().copied().fold(0., f64::max);
        for (open, room) in self.open.iter_mut().zip(room) {
            *open = room > best * if *open { CLOSES } else { OPENS };
        }

        let [_, left, top, _] = Side::ALL.map(|side| side.along(window));
        // Backwards on the right, so that the bass is at the bottom there too. The outline is
        // closed, so a path can go on past its start.
        let (from, to) = match self.open {
            [false, true, false, false] => left,
            [false, false, true, false] => top,
            [false, false, false, true] => (1. - left.0, top.1),
            [true, false, false, false] => (left.0, -left.0),
            [false, true, true, false] => (left.0, top.1),
            [false, false, true, true] => (1. - left.0, top.0),
            [true, true, false, false] => (-left.0, left.1),
            [true, false, false, true] => (left.0, -left.1),
            _ => return Way::Around,
        };
        let places = (0..PLACES)
            .map(|i| mix(from, to, (i as f64 + 0.5) / PLACES as f64))
            .filter_map(|along| opening(window, along, canvas))
            .collect();
        Way::Along(places)
    }
}

fn mix(from: f64, to: f64, t: f64) -> f64 {
    from + (to - from) * t
}

/// Whether paint can come out from under a window anywhere.
pub fn has_opening(window: Rectangle<f64, Logical>, canvas: &Visible) -> bool {
    (0..PLACES).any(|i| opening(window, i as f64 / PLACES as f64, canvas).is_some())
}

/// Like [`on_outline()`], if the canvas is visible there.
pub fn opening(window: Rectangle<f64, Logical>, along: f64, canvas: &Visible) -> Option<Place> {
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

    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rectangle<f64, Logical> {
        Rectangle::new(Point::from((x, y)), Size::from((w, h)))
    }

    fn window() -> Rectangle<f64, Logical> {
        rect(100., 100., 400., 200.)
    }

    /// The first and the last place of a window in a view of 1000 × 600.
    fn ends(
        window: Rectangle<f64, Logical>,
        others: &[Rectangle<f64, Logical>],
    ) -> Option<[Place; 2]> {
        let covers = others.iter().copied().chain([window]);
        let canvas = Visible::new(rect(0., 0., 1000., 600.), covers);
        match Outlet::default().find(window, &canvas) {
            Way::Around => None,
            Way::Along(places) => Some([places[0], *places.last().unwrap()]),
        }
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
    fn a_window_that_fills_the_view_has_no_opening() {
        let view = Rectangle::from_size(Size::from((1000., 600.)));
        let canvas = Visible::new(view, []);
        assert!(!has_opening(view, &canvas));
        let window = Rectangle::new(Point::from((0., 40.)), Size::from((1000., 560.)));
        assert!(has_opening(window, &canvas));
    }

    #[test]
    fn a_window_with_room_on_opposite_sides_wears_its_sound_around_it() {
        assert_eq!(ends(rect(300., 150., 400., 300.), &[]), None);
        assert_eq!(ends(rect(300., 12., 400., 576.), &[]), None);
        assert_eq!(ends(rect(12., 200., 976., 200.), &[]), None);
    }

    #[test]
    fn sound_comes_out_of_the_one_side_with_room() {
        let out = |x, y| Point::from((x, y));
        // On the right, the bass at the bottom.
        let [bass, highs] = ends(rect(500., 12., 488., 576.), &[]).unwrap();
        assert!(bass.1 == out(-1., 0.) && highs.1 == out(-1., 0.));
        assert!(bass.0.x == 500. && bass.0.y > 560. && highs.0.y < 40.);
        // On the left.
        let [bass, highs] = ends(rect(12., 12., 488., 576.), &[]).unwrap();
        assert!(bass.1 == out(1., 0.) && highs.1 == out(1., 0.));
        assert!(bass.0.x == 500. && bass.0.y > 560. && highs.0.y < 40.);
        // At the top and at the bottom, the bass on the left.
        for (y, side) in [(12., 1.), (300., -1.)] {
            let [bass, highs] = ends(rect(12., y, 976., 288.), &[]).unwrap();
            assert!(bass.1 == out(0., side) && highs.1 == out(0., side));
            assert!(bass.0.x < 40. && highs.0.x > 960.);
        }
    }

    #[test]
    fn sound_goes_around_the_corner_with_room() {
        let side = |window| ends(window, &[]).map(|ends| ends.map(|(_, out)| (out.x, out.y)));
        let (left, right, up, down) = ((-1., 0.), (1., 0.), (0., -1.), (0., 1.));
        assert_eq!(side(rect(588., 288., 400., 300.)), Some([left, up]));
        assert_eq!(side(rect(12., 288., 400., 300.)), Some([right, up]));
        assert_eq!(side(rect(588., 12., 400., 300.)), Some([down, left]));
        assert_eq!(side(rect(12., 12., 400., 300.)), Some([down, right]));
    }

    #[test]
    fn it_is_the_room_that_counts_and_not_the_place() {
        // In the middle, but with something right to the right of it.
        let window = rect(300., 12., 400., 576.);
        let [bass, highs] = ends(window, &[rect(712., 12., 276., 576.)]).unwrap();
        assert!(bass.1.x == -1. && highs.1.x == -1.);
        // What's in front of a part of the side is left out.
        let others = [rect(712., 12., 276., 576.), rect(200., 400., 150., 200.)];
        let [bass, _] = ends(window, &others).unwrap();
        assert!(bass.0.y < 400.);
    }

    #[test]
    fn a_window_that_moves_a_bit_does_not_flip() {
        let view = rect(0., 0., 1000., 600.);
        let mut outlet = Outlet::default();
        let mut around = |right: f64| {
            let window = rect(600. - right, 12., 400., 576.);
            outlet.find(window, &Visible::new(view, [window])) == Way::Around
        };
        assert!(!around(12.));
        assert!(!around(110.));
        assert!(around(130.));
        assert!(around(100.));
        assert!(!around(60.));
    }
}

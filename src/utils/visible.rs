//! What can be seen, so that nothing is kept, computed or drawn where it can't.

use smithay::utils::{Coordinate, Logical, Point, Rectangle, Size};

/// What `others` leave of `rects`.
///
/// Takes one at a time: Smithay skips some when it subtracts from many at once.
pub fn subtract<N: Coordinate, Kind>(
    rects: impl IntoIterator<Item = Rectangle<N, Kind>>,
    others: impl IntoIterator<Item = Rectangle<N, Kind>>,
) -> Vec<Rectangle<N, Kind>> {
    others
        .into_iter()
        .fold(rects.into_iter().collect(), |rects, other| {
            rects
                .into_iter()
                .flat_map(|rect: Rectangle<N, Kind>| rect.subtract_rect(other))
                .collect()
        })
}

/// Gaps at the edge of the view up to this wide, in logical pixels, don't count: those are what the
/// ragged edges of a window that fills the view leave.
const FRINGE: f64 = 10.;

/// `cover`, up to the edges of the view that it almost reaches.
fn without_fringe(
    view: Rectangle<f64, Logical>,
    cover: Rectangle<f64, Logical>,
) -> Rectangle<f64, Logical> {
    let snap = |pos: f64, edge: f64| {
        if (pos - edge).abs() < FRINGE {
            edge
        } else {
            pos
        }
    };
    let (start, end) = (view.loc, view.loc + view.size);
    let far = cover.loc + cover.size;
    Rectangle::from_extremities(
        (snap(cover.loc.x, start.x), snap(cover.loc.y, start.y)),
        (snap(far.x, end.x), snap(far.y, end.y)),
    )
}

/// The parts of a view that nothing covers.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Visible(Vec<Rectangle<f64, Logical>>);

impl Visible {
    pub fn new(
        view: Rectangle<f64, Logical>,
        covers: impl IntoIterator<Item = Rectangle<f64, Logical>>,
    ) -> Self {
        let covers = covers
            .into_iter()
            .filter_map(|cover| cover.intersection(view))
            .map(|cover| without_fringe(view, cover));
        Self(subtract([view], covers))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, point: Point<f64, Logical>) -> bool {
        self.0.iter().any(|rect| rect.contains(point))
    }

    pub fn overlaps(&self, area: Rectangle<f64, Logical>) -> bool {
        self.0.iter().any(|rect| rect.overlaps(area))
    }

    /// How far one can go from a point in a direction, a unit vector, until something is in the way.
    pub fn run(&self, from: Point<f64, Logical>, direction: Point<f64, Logical>) -> f64 {
        let mut gone = 0.;
        let mut pos = from;
        // The parts don't overlap, so every one is left for the next at most once.
        for _ in 0..self.0.len() {
            let Some(part) = self.0.iter().find(|part| part.contains(pos)) else {
                break;
            };
            let side = |pos: f64, direction: f64, start: f64, size: f64| {
                if direction > 0. {
                    (start + size - pos) / direction
                } else if direction < 0. {
                    (start - pos) / direction
                } else {
                    f64::MAX
                }
            };
            let across = side(pos.x, direction.x, part.loc.x, part.size.w);
            let down = side(pos.y, direction.y, part.loc.y, part.size.h);
            // A bit into the next part.
            gone += across.min(down) + 0.01;
            pos = from + direction.upscale(gone);
        }
        gone
    }

    /// For every part, what of it is under the given areas: one rectangle around all of them.
    pub fn around<'a>(
        &'a self,
        areas: &'a [Rectangle<f64, Logical>],
    ) -> impl Iterator<Item = Rectangle<f64, Logical>> + 'a {
        self.0.iter().filter_map(move |part| {
            areas
                .iter()
                .filter_map(|area| area.intersection(*part))
                .reduce(|a, b| a.merge(b))
        })
    }

    /// Like [`Self::around()`], but follows the areas closely, in strips of the given height that
    /// don't overlap.
    pub fn strips<'a>(
        &'a self,
        areas: &'a [Rectangle<f64, Logical>],
        height: f64,
    ) -> impl Iterator<Item = Rectangle<f64, Logical>> + 'a {
        self.around(areas).flat_map(move |around| {
            // From left to right, once for all strips.
            let mut areas: Vec<_> = areas
                .iter()
                .filter_map(|area| area.intersection(around))
                .collect();
            areas.sort_unstable_by(|a, b| a.loc.x.total_cmp(&b.loc.x));

            let count = (around.size.h / height).ceil() as usize;
            let mut strips: Vec<Rectangle<f64, Logical>> = Vec::new();
            for i in 0..count {
                let y = i as f64 * height;
                let strip = Rectangle::new(
                    around.loc + Point::from((0., y)),
                    Size::from((around.size.w, height.min(around.size.h - y))),
                );
                let first = strips.len();
                for area in areas.iter().filter(|area| area.overlaps(strip)) {
                    let (from, to) = (area.loc.x, area.loc.x + area.size.w);
                    match strips[first..].last_mut() {
                        Some(last) if from <= last.loc.x + last.size.w => {
                            last.size.w = last.size.w.max(to - last.loc.x);
                        }
                        _ => strips.push(Rectangle::new(
                            Point::from((from, strip.loc.y)),
                            Size::from((to - from, strip.size.h)),
                        )),
                    }
                }
            }
            strips
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rectangle<f64, Logical> {
        Rectangle::new(Point::from((x, y)), Size::from((w, h)))
    }

    #[test]
    fn covered_parts_are_not_visible() {
        let visible = Visible::new(rect(0., 0., 100., 100.), [rect(20., 0., 80., 100.)]);
        assert!(visible.contains(Point::from((10., 50.))));
        assert!(!visible.contains(Point::from((50., 50.))));
        assert!(visible.overlaps(rect(15., 10., 50., 5.)));
        assert!(!visible.overlaps(rect(30., 10., 50., 5.)));

        let around: Vec<_> = visible
            .around(&[rect(-5., 10., 10., 10.), rect(10., 50., 30., 10.)])
            .collect();
        assert_eq!(around, [rect(0., 10., 20., 50.)]);
    }

    #[test]
    fn every_cover_hides_all_that_is_under_it() {
        let covers = [rect(10., 10., 30., 40.), rect(41., 0., 59., 60.)];
        let visible = Visible::new(rect(0., 0., 100., 60.), covers);
        for cover in covers {
            assert!(!visible.overlaps(cover));
        }
        assert!(visible.contains(Point::from((40.5, 30.))));
    }

    #[test]
    fn ragged_edges_at_the_edge_of_the_view_show_nothing() {
        let view = rect(0., 0., 100., 100.);
        assert!(Visible::new(view, [rect(9., 9., 82., 82.)]).is_empty());
        assert!(!Visible::new(view, [rect(9., 9., 71., 82.)]).is_empty());
        // Neither does what's past it.
        let visible = Visible::new(view, [rect(0., 103., 100., 1.)]);
        assert!(visible.contains(Point::from((50., 99.))));
    }

    #[test]
    fn one_can_go_until_something_is_in_the_way() {
        // Around a hole in the middle.
        let visible = Visible::new(rect(0., 0., 100., 100.), [rect(40., 40., 20., 20.)]);
        let run = |x: f64, y: f64, dx: f64, dy: f64| {
            visible
                .run(Point::from((x, y)), Point::from((dx, dy)))
                .round()
        };
        assert_eq!(run(10., 50., 1., 0.), 30.);
        assert_eq!(run(10., 10., 1., 0.), 90.);
        assert_eq!(run(10., 10., 0., 1.), 90.);
        assert_eq!(run(90., 90., -1., 0.), 90.);
        assert_eq!(run(50., 50., 1., 0.), 0.);
        assert_eq!(run(10., 10., 0.8, 0.6), 50.);
    }

    #[test]
    fn strips_follow_the_areas_without_overlapping() {
        let visible = Visible::new(rect(0., 0., 100., 100.), []);
        let areas = [
            rect(0., 0., 20., 15.),
            rect(10., 0., 20., 10.),
            rect(60., 0., 10., 10.),
        ];
        let strips: Vec<_> = visible.strips(&areas, 10.).collect();
        assert_eq!(
            strips,
            [
                rect(0., 0., 30., 10.),
                rect(60., 0., 10., 10.),
                rect(0., 10., 20., 5.),
            ]
        );
    }

    #[test]
    fn a_view_covered_entirely_has_nothing_visible() {
        let view = rect(0., 0., 100., 100.);
        assert!(Visible::new(view, [view]).is_empty());
    }
}

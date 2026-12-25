//! What can be seen, so that nothing is kept, computed or drawn where it can't.

use smithay::utils::{Logical, Point, Rectangle, Size};

/// The parts of a view that nothing covers.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Visible(Vec<Rectangle<f64, Logical>>);

impl Visible {
    pub fn new(
        view: Rectangle<f64, Logical>,
        covers: impl IntoIterator<Item = Rectangle<f64, Logical>>,
    ) -> Self {
        Self(view.subtract_rects(covers))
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
            let count = (around.size.h / height).ceil() as usize;
            (0..count).flat_map(move |i| {
                let y = i as f64 * height;
                let strip = Rectangle::new(
                    around.loc + Point::from((0., y)),
                    Size::from((around.size.w, height.min(around.size.h - y))),
                );
                let mut spans: Vec<_> = areas
                    .iter()
                    .filter_map(|area| area.intersection(strip))
                    .map(|area| (area.loc.x, area.loc.x + area.size.w))
                    .collect();
                spans.sort_by(|a, b| a.0.total_cmp(&b.0));
                spans.dedup_by(|next, last| {
                    let touches = next.0 <= last.1;
                    if touches {
                        last.1 = last.1.max(next.1);
                    }
                    touches
                });
                spans.into_iter().map(move |(from, to)| {
                    Rectangle::new(
                        Point::from((from, strip.loc.y)),
                        Size::from((to - from, strip.size.h)),
                    )
                })
            })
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

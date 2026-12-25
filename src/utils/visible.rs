//! What can be seen, so that nothing is kept, computed or drawn where it can't.

use smithay::utils::{Logical, Point, Rectangle};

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
    pub fn around(
        &self,
        areas: impl Iterator<Item = Rectangle<f64, Logical>> + Clone,
    ) -> impl Iterator<Item = Rectangle<f64, Logical>> + '_ {
        let areas: Vec<_> = areas.collect();
        self.0.iter().filter_map(move |part| {
            areas
                .iter()
                .filter_map(|area| area.intersection(*part))
                .reduce(|a, b| a.merge(b))
        })
    }
}

#[cfg(test)]
mod tests {
    use smithay::utils::Size;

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
            .around([rect(-5., 10., 10., 10.), rect(10., 50., 30., 10.)].into_iter())
            .collect();
        assert_eq!(around, [rect(0., 10., 20., 50.)]);
    }

    #[test]
    fn a_view_covered_entirely_has_nothing_visible() {
        let view = rect(0., 0., 100., 100.);
        assert!(Visible::new(view, [view]).is_empty());
    }
}

//! Which way the brush strokes of a picture go, so that things can move along them.

use smithay::utils::{Logical, Point, Size};

/// How many cells of the grooves are averaged around each one, in each direction.
const AROUND: usize = 2;

/// Difference in height between neighboring cells that counts as a clear stroke.
const CLEAR: f32 = 0.02;

/// The direction of the strokes in every cell of a grid over the picture.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Grooves {
    width: usize,
    height: usize,
    /// Unit vector along the stroke, times how clear it is, from 0 to 1.
    cells: Vec<(f32, f32)>,
}

impl Grooves {
    /// Finds the strokes from the heights of the paint, in [0, 1], in rows of `width`.
    pub fn from_heights(width: usize, heights: &[f32]) -> Self {
        if width == 0 {
            return Self::default();
        }
        let height = heights.len() / width;
        let at = |x: usize, y: usize| heights[y.min(height - 1) * width + x.min(width - 1)];

        // Structure tensor: strokes go across the direction in which the height changes most.
        let mut slopes = Vec::with_capacity(heights.len());
        for y in 0..height {
            for x in 0..width {
                slopes.push((
                    (at(x + 1, y) - at(x.saturating_sub(1), y)) / 2.,
                    (at(x, y + 1) - at(x, y.saturating_sub(1))) / 2.,
                ));
            }
        }

        let mut cells = Vec::with_capacity(heights.len());
        for y in 0..height {
            for x in 0..width {
                let (mut xx, mut xy, mut yy, mut count) = (0., 0., 0., 0.);
                for v in y.saturating_sub(AROUND)..=(y + AROUND).min(height - 1) {
                    for u in x.saturating_sub(AROUND)..=(x + AROUND).min(width - 1) {
                        let (dx, dy) = slopes[v * width + u];
                        xx += dx * dx;
                        xy += dx * dy;
                        yy += dy * dy;
                        count += 1.;
                    }
                }
                let (xx, xy, yy) = (xx / count, xy / count, yy / count);
                let across = 0.5 * (2. * xy).atan2(xx - yy);
                let clear = (xx - yy).hypot(2. * xy) / (xx + yy + CLEAR * CLEAR);
                cells.push((-across.sin() * clear, across.cos() * clear));
            }
        }

        Self {
            width,
            height,
            cells,
        }
    }

    /// The direction of the stroke at a point of a picture of the given size, on the side that
    /// `heading` points to, and how clear it is.
    pub fn along(
        &self,
        size: Size<f64, Logical>,
        pos: Point<f64, Logical>,
        heading: Point<f64, Logical>,
    ) -> Option<(Point<f64, Logical>, f64)> {
        let cell = |v: f64, size: f64, count: usize| {
            let i = v / size * count as f64;
            (i >= 0. && i < count as f64).then_some(i as usize)
        };
        let x = cell(pos.x, size.w, self.width)?;
        let y = cell(pos.y, size.h, self.height)?;
        let (x, y) = self.cells[y * self.width + x];
        let (x, y) = (f64::from(x), f64::from(y));

        let clear = (x * x + y * y).sqrt();
        if clear < 0.01 {
            return None;
        }
        let side = if x * heading.x + y * heading.y < 0. {
            -1.
        } else {
            1.
        };
        Some((Point::from((x, y)).upscale(side / clear), clear.min(1.)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size() -> Size<f64, Logical> {
        Size::from((160., 160.))
    }

    fn picture(height: impl Fn(f32, f32) -> f32) -> Grooves {
        let heights: Vec<_> = (0..16 * 16)
            .map(|i| height((i % 16) as f32, (i / 16) as f32))
            .collect();
        Grooves::from_heights(16, &heights)
    }

    #[test]
    fn strokes_are_followed_to_the_side_one_is_heading() {
        // Stripes that go down.
        let grooves = picture(|x, _| (x * 1.5).sin() * 0.5 + 0.5);
        let middle = Point::from((80., 80.));
        let (down, clear) = grooves
            .along(size(), middle, Point::from((0.4, 1.)))
            .unwrap();
        assert!(down.y > 0.99 && down.x.abs() < 0.1 && clear > 0.8);
        let (up, _) = grooves
            .along(size(), middle, Point::from((0.4, -1.)))
            .unwrap();
        assert!(up.y < -0.99);

        // Diagonal ones.
        let grooves = picture(|x, y| ((x - y) * 1.1).sin() * 0.5 + 0.5);
        let (dir, _) = grooves
            .along(size(), middle, Point::from((1., 0.)))
            .unwrap();
        assert!((dir.x - dir.y).abs() < 0.1 && dir.x > 0.6);
    }

    #[test]
    fn nothing_to_follow_on_a_flat_picture_or_outside() {
        let heading = Point::from((1., 0.));
        let flat = picture(|_, _| 0.5);
        assert!(flat
            .along(size(), Point::from((80., 80.)), heading)
            .is_none());
        let grooves = picture(|x, _| (x * 1.5).sin() * 0.5 + 0.5);
        assert!(grooves
            .along(size(), Point::from((-1., 80.)), heading)
            .is_none());
        assert!(grooves
            .along(size(), Point::from((80., 160.)), heading)
            .is_none());
        assert_eq!(Grooves::from_heights(0, &[]), Grooves::default());
    }
}

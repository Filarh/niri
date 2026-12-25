//! Wet paint as a film of water on the canvas. It's a grid of how much there is and where it's
//! going: paint pushes its neighbors, so it spreads, flows together, runs along the strokes of the
//! canvas, and parts where they do. Nothing is left to chance, and none is made up on the way.

use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::utils::grooves::Grooves;
use crate::utils::visible::Visible;

/// Size of a cell, in logical pixels.
pub const CELL: f64 = 8.;
/// Thickness below which paint doesn't cover the canvas anymore.
pub const THIN: f32 = 0.17;
/// How far paint creeps along the grain of the canvas, in logical pixels.
pub const CREEP: f64 = 22.;
/// Cells on each side of the blocks in which wet paint is looked for.
const BLOCK: usize = 4;

/// How fast paint that drains gets faster, in logical pixels per second squared.
const DRAINS: f32 = 560.;
/// How strongly paint pushes its neighbors, in logical pixels per second squared, times a pixel.
const PRESSURE: f32 = 11_000.;
/// Thickness that it draws itself together to.
const COHERES: f32 = 0.45;
/// Drag of thick paint per second, and what the canvas adds to that the thinner it is.
pub const DRAG: f64 = 0.8;
const STICKS: f32 = 0.05;
/// Thickness that stays where it is, as a stain.
const STAINS: f32 = 0.05;
/// Drag across the strokes of the canvas, per second.
const LANES: f32 = 12.;
/// Part of the speed that paint keeps as it turns into a lane.
const TURNS: f32 = 0.95;
/// Fastest that paint gets, in logical pixels per second.
pub const FASTEST: f64 = 950.;
/// Part of a cell that paint moves at once at most.
const LEAP: f32 = 0.45;

/// How fast still paint dries, and how fast it gets thinner, per second.
const DRIES: f32 = 2.4;
const THINS: f32 = 0.35;
/// How wet paint is that's as good as dry.
const DRY: f32 = 0.03;
/// Speed at which it does so half as fast, since it keeps running.
const RUNS: f32 = 22.;

/// How fast paint takes the speed of what pushes it, per second.
const TAKES: f32 = 9.;
/// How far around it the pointer drags wet paint along, in logical pixels.
const STIR_REACH: f64 = 60.;
/// How much of the way of the pointer paint takes, per second.
const STIR: f64 = 5.;

/// Color of paint, as a place in the palette: it changes along with the palette.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pigment {
    /// From 0 for the bass to 1 for the highs.
    pub pitch: f32,
    /// From 0 for calm to 1 for the hardest beats.
    pub heat: f32,
}

/// Paint in one cell. All but the first are times the thickness, so that they add up.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Cell {
    thickness: f32,
    run: [f32; 2],
    /// Where it drains to, see [`Pour::drains`].
    drain: [f32; 2],
    pitch: f32,
    heat: f32,
    /// How wet it still is, from 1 to 0 for dry.
    wetness: f32,
}

impl Cell {
    fn part(&self, part: f32) -> Self {
        Self {
            thickness: self.thickness * part,
            run: self.run.map(|run| run * part),
            drain: self.drain.map(|drain| drain * part),
            pitch: self.pitch * part,
            heat: self.heat * part,
            wetness: self.wetness * part,
        }
    }

    fn add(&mut self, other: &Self) {
        self.thickness += other.thickness;
        self.run[0] += other.run[0];
        self.run[1] += other.run[1];
        self.drain[0] += other.drain[0];
        self.drain[1] += other.drain[1];
        self.pitch += other.pitch;
        self.heat += other.heat;
        self.wetness += other.wetness;
    }

    fn velocity(&self) -> [f32; 2] {
        self.run.map(|run| run / self.thickness)
    }

    fn is_wet(&self) -> bool {
        self.thickness > 0.
    }
}

/// Paint that comes out somewhere.
#[derive(Debug, Clone, Copy)]
pub struct Pour {
    pub pos: Point<f64, Logical>,
    pub radius: f64,
    /// In logical pixels per second.
    pub velocity: Point<f64, Logical>,
    /// Keeps it running, as if the canvas were tilted: a direction, 1 long at most.
    pub drains: Point<f64, Logical>,
    /// How thick it's there: only what's missing is added.
    pub thickness: f64,
    pub pigment: Pigment,
}

/// Turns the paint around a place.
#[derive(Debug, Clone, Copy)]
pub struct Whirl {
    pub center: Point<f64, Logical>,
    pub radius: f64,
    /// Speed at the outside, in logical pixels per second: negative for the other way around.
    pub speed: f64,
}

/// All the wet paint on a canvas.
#[derive(Debug, Default)]
pub struct Film {
    columns: usize,
    rows: usize,
    cells: Vec<Cell>,
    /// For the next step.
    next: Vec<Cell>,
    /// Where paint can be.
    open: Vec<bool>,
    /// The canvas that the above is for.
    canvas: Visible,
    /// First and last row and column with paint, and one around that.
    wet: Option<Span>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Span {
    x: (usize, usize),
    y: (usize, usize),
}

impl Span {
    fn merge(self, other: Self) -> Self {
        Self {
            x: (self.x.0.min(other.x.0), self.x.1.max(other.x.1)),
            y: (self.y.0.min(other.y.0), self.y.1.max(other.y.1)),
        }
    }
}

fn middle(x: usize, y: usize) -> Point<f64, Logical> {
    Point::from((x as f64 + 0.5, y as f64 + 0.5)).upscale(CELL)
}

impl Film {
    pub fn is_empty(&self) -> bool {
        self.wet.is_none()
    }

    /// Number of columns and rows.
    pub fn size(&self) -> (usize, usize) {
        (self.columns, self.rows)
    }

    /// Lets paint be only on what's visible of a canvas of the given size.
    pub fn set_canvas(&mut self, size: Size<f64, Logical>, canvas: &Visible) {
        let count = |length: f64| (length / CELL).ceil().max(1.) as usize;
        let (columns, rows) = (count(size.w), count(size.h));
        if (columns, rows) != (self.columns, self.rows) {
            *self = Self {
                columns,
                rows,
                cells: vec![Cell::default(); columns * rows],
                next: vec![Cell::default(); columns * rows],
                ..Self::default()
            };
        } else if self.canvas == *canvas {
            return;
        }
        self.canvas = canvas.clone();
        self.open.clear();
        self.open.extend(
            (0..rows)
                .flat_map(|y| (0..columns).map(move |x| middle(x, y)))
                // Also a bit under what covers it, so that it doesn't end short of that.
                .map(|pos| {
                    let around = Point::from((CELL, CELL));
                    canvas.overlaps(Rectangle::from_extremities(pos - around, pos + around))
                }),
        );
        for (cell, open) in self.cells.iter_mut().zip(&self.open) {
            if !open {
                *cell = Cell::default();
            }
        }
    }

    /// The cells that a circle touches.
    fn around(&self, center: Point<f64, Logical>, radius: f64) -> Option<Span> {
        let span = |center: f64, count: usize| {
            let from = ((center - radius) / CELL - 0.5).ceil().max(0.);
            let to = ((center + radius) / CELL - 0.5)
                .floor()
                .min(count as f64 - 1.);
            (from <= to).then_some((from as usize, to as usize))
        };
        Some(Span {
            x: span(center.x, self.columns)?,
            y: span(center.y, self.rows)?,
        })
    }

    /// Goes over the open cells in a circle, with how far they are from the center, and how close
    /// relative to the radius, from 1 to 0.
    fn within(
        &mut self,
        center: Point<f64, Logical>,
        radius: f64,
        mut each: impl FnMut(&mut Cell, Point<f64, Logical>, f64),
    ) -> Option<Span> {
        let span = self.around(center, radius)?;
        for y in span.y.0..=span.y.1 {
            for x in span.x.0..=span.x.1 {
                let i = y * self.columns + x;
                let off = middle(x, y) - center;
                let near = 1. - (off.x * off.x + off.y * off.y) / (radius * radius);
                if near > 0. && self.open[i] {
                    each(&mut self.cells[i], off, near);
                }
            }
        }
        Some(span)
    }

    pub fn pour(&mut self, pour: &Pour) {
        let Pigment { pitch, heat } = pour.pigment;
        let velocity = [pour.velocity.x as f32, pour.velocity.y as f32];
        let drains = [pour.drains.x as f32, pour.drains.y as f32];
        // Even the finest reaches one cell.
        let span = self.within(pour.pos, pour.radius.max(CELL) * 1.3, |cell, _, near| {
            let missing = (pour.thickness * near.sqrt()) as f32 - cell.thickness;
            if missing > 0. {
                cell.add(&Cell {
                    thickness: missing,
                    run: velocity.map(|v| v * missing),
                    drain: drains.map(|v| v * missing),
                    pitch: pitch * missing,
                    heat: heat * missing,
                    wetness: 0.,
                });
            }
            cell.wetness = cell.thickness;
        });
        self.wet = match (self.wet, span) {
            (Some(a), Some(b)) => Some(a.merge(b)),
            (a, b) => a.or(b),
        };
    }

    pub fn whirl(&mut self, dt: f64, whirl: &Whirl) {
        let taken = 1. - (-TAKES * dt as f32).exp();
        self.within(whirl.center, whirl.radius, |cell, off, near| {
            let far = (1. - near).sqrt();
            // In towards the middle as it goes around, and all the more so from the outside.
            let turn = Point::<f64, Logical>::from((-off.y, off.x)).upscale(whirl.speed);
            let sink = off.upscale(whirl.speed.abs() * (0.25 + far * far * 0.5));
            let to = (turn - sink).downscale(whirl.radius);
            for (run, to) in cell.run.iter_mut().zip([to.x, to.y]) {
                *run += (to as f32 * cell.thickness - *run) * taken;
            }
            // It doesn't dry while it's kept going.
            cell.wetness += (cell.thickness - cell.wetness) * taken;
        });
    }

    /// Drags wet paint along with something that moved from `from` to `to`.
    pub fn stir(&mut self, from: Point<f64, Logical>, to: Point<f64, Logical>) {
        if self.is_empty() {
            return;
        }
        let moved = (to - from).upscale(STIR);
        self.within(to, STIR_REACH, |cell, _, near| {
            let part = near as f32 * cell.thickness;
            cell.run[0] += moved.x as f32 * part;
            cell.run[1] += moved.y as f32 * part;
        });
    }

    /// Advances the paint by `dt` seconds. It follows the strokes as much as told, 1 for the usual.
    pub fn advance(&mut self, dt: f64, size: Size<f64, Logical>, grooves: Option<(&Grooves, f64)>) {
        let Some(span) = self.wet else {
            return;
        };
        let dt = dt as f32;
        let fastest = self.slow_down(dt, span, size, grooves);
        // What the pressure can add to that.
        let fastest = (fastest + PRESSURE.sqrt()).min(FASTEST as f32 * 1.4);
        let steps = (fastest * dt / (LEAP * CELL as f32)).ceil().max(1.);
        for _ in 0..steps as usize {
            let Some(span) = self.wet else {
                return;
            };
            self.push(dt / steps, span);
            self.run(dt / steps, span);
        }
    }

    /// Lets the canvas slow the paint down, and part of it evaporate. Returns how fast it still is.
    fn slow_down(
        &mut self,
        dt: f32,
        span: Span,
        size: Size<f64, Logical>,
        grooves: Option<(&Grooves, f64)>,
    ) -> f32 {
        let mut fastest = 0f32;
        for y in span.y.0..=span.y.1 {
            for x in span.x.0..=span.x.1 {
                let cell = &mut self.cells[y * self.columns + x];
                if !cell.is_wet() {
                    continue;
                }
                let thickness = cell.thickness;
                let drag = DRAG as f32 + STICKS / (thickness * thickness);
                let mut kept = [(-drag * dt).exp(); 2].map(|kept| kept.max(0.));
                let [mut u, mut v] = cell.velocity();
                u += cell.drain[0] / thickness * DRAINS * dt;
                v += cell.drain[1] / thickness * DRAINS * dt;

                if let Some((grooves, winding)) = grooves {
                    let heading = Point::from((f64::from(u), f64::from(v)));
                    if let Some((along, clear)) = grooves.along(size, middle(x, y), heading) {
                        let (a, b) = (along.x as f32, along.y as f32);
                        let ahead = u * a + v * b;
                        let aside = v * a - u * b;
                        let across = aside * (-LANES * (winding * clear) as f32 * dt).exp();
                        // It turns into the lane, rather than only being held up by its sides.
                        let held_up = ahead.hypot(aside) - ahead.hypot(across);
                        let along = ahead + held_up * TURNS;
                        u = along * a - across * b;
                        v = along * b + across * a;
                    }
                }
                kept[0] *= u;
                kept[1] *= v;
                let speed = kept[0].hypot(kept[1]);
                fastest = fastest.max(speed);

                let still = RUNS / (RUNS + speed) * dt;
                let mut left = cell.part((-THINS * still).exp());
                left.run = kept.map(|v| v * left.thickness);
                left.wetness *= (-DRIES * still).exp();
                let is_dry = left.thickness <= THIN * 0.2 || left.wetness <= DRY * left.thickness;
                *cell = if is_dry { Cell::default() } else { left };
            }
        }
        fastest
    }

    /// Paint pushes from where it's thick to where it's thin, and draws itself together where it's
    /// too thin for that.
    fn push(&mut self, dt: f32, span: Span) {
        let pressure = |thickness: f32| thickness * (thickness * 0.5 - COHERES);
        let factor = -PRESSURE * dt / (2. * CELL as f32);
        let most = FASTEST as f32;
        for y in span.y.0..=span.y.1 {
            for x in span.x.0..=span.x.1 {
                let i = y * self.columns + x;
                let thickness = self.cells[i].thickness;
                if thickness <= STAINS {
                    continue;
                }
                // Nothing gets through the sides of what isn't open.
                let at = |inside: bool, i: usize| {
                    let i = if inside && self.open[i] {
                        i
                    } else {
                        usize::MAX
                    };
                    pressure(self.cells.get(i).map_or(thickness, |cell| cell.thickness))
                };
                let left = at(x > 0, i.wrapping_sub(1));
                let right = at(x + 1 < self.columns, i + 1);
                let above = at(y > 0, i.wrapping_sub(self.columns));
                let below = at(y + 1 < self.rows, i + self.columns);
                let cell = &mut self.cells[i];
                for (run, slope) in cell.run.iter_mut().zip([right - left, below - above]) {
                    let limit = most * thickness;
                    *run = (*run + slope * factor * thickness).clamp(-limit, limit);
                }
            }
        }
    }

    /// Everything goes where it's going.
    fn run(&mut self, dt: f32, span: Span) {
        let (columns, rows) = (self.columns, self.rows);
        let grown = Span {
            x: (span.x.0.saturating_sub(1), (span.x.1 + 1).min(columns - 1)),
            y: (span.y.0.saturating_sub(1), (span.y.1 + 1).min(rows - 1)),
        };
        for y in grown.y.0..=grown.y.1 {
            let row = y * columns + grown.x.0..=y * columns + grown.x.1;
            self.next[row.clone()].copy_from_slice(&self.cells[row]);
        }

        let far = dt / CELL as f32;
        for y in span.y.0..=span.y.1 {
            for x in span.x.0..=span.x.1 {
                let i = y * columns + x;
                let cell = self.cells[i];
                if cell.thickness <= STAINS {
                    continue;
                }
                let loose = 1. - STAINS / cell.thickness;
                let [u, v] = cell.velocity();
                let to = |pos: usize, count: usize, v: f32, stride: usize| {
                    if v > 0. {
                        (pos + 1 < count).then(|| i + stride)
                    } else {
                        (pos > 0).then(|| i - stride)
                    }
                };
                for (axis, v, to) in [
                    (0, u, to(x, columns, u, 1)),
                    (1, v, to(y, rows, v, columns)),
                ] {
                    let part = (v.abs() * far).min(0.5) * loose;
                    match to {
                        // It runs up against what isn't open.
                        Some(to) if !self.open[to] => self.next[i].run[axis] -= cell.run[axis],
                        to => {
                            let gone = cell.part(part);
                            self.next[i].add(&cell.part(-part));
                            // Off the canvas otherwise.
                            if let Some(to) = to {
                                self.next[to].add(&gone);
                            }
                        }
                    }
                }
            }
        }
        std::mem::swap(&mut self.cells, &mut self.next);
        self.wet = self.find_wet(grown);
    }

    fn find_wet(&self, within: Span) -> Option<Span> {
        let mut wet: Option<Span> = None;
        for y in within.y.0..=within.y.1 {
            let row = &self.cells[y * self.columns..][within.x.0..=within.x.1];
            let Some(first) = row.iter().position(Cell::is_wet) else {
                continue;
            };
            let last = row.iter().rposition(Cell::is_wet).unwrap_or(first);
            let row = Span {
                x: (within.x.0 + first, within.x.0 + last),
                y: (y, y),
            };
            wet = Some(wet.map_or(row, |wet| wet.merge(row)));
        }
        wet
    }

    /// Everything that the paint can touch.
    pub fn areas(&self) -> Vec<Rectangle<f64, Logical>> {
        let mut areas = Vec::new();
        let Some(wet) = self.wet else {
            return areas;
        };
        let block = BLOCK as f64 * CELL;
        // The paint is smoothed out over the cells around it.
        let more = CREEP + CELL;
        for y in wet.y.0 / BLOCK..=wet.y.1 / BLOCK {
            let mut run: Option<(usize, usize)> = None;
            // One more, which is always dry, to end the last run.
            for x in wet.x.0 / BLOCK..=wet.x.1 / BLOCK + 1 {
                if self.is_block_wet(x, y) {
                    run = Some((run.map_or(x, |run| run.0), x));
                } else if let Some((from, to)) = run.take() {
                    let loc = Point::from((from as f64, y as f64)).upscale(block);
                    let size = Size::from(((to - from + 1) as f64 * block, block));
                    areas.push(Rectangle::new(
                        loc - Point::from((more, more)),
                        size + Size::from((more * 2., more * 2.)),
                    ));
                }
            }
        }
        areas
    }

    fn is_block_wet(&self, x: usize, y: usize) -> bool {
        let columns = x * BLOCK..((x + 1) * BLOCK).min(self.columns);
        !columns.is_empty()
            && (y * BLOCK..((y + 1) * BLOCK).min(self.rows)).any(|y| {
                self.cells[y * self.columns..][columns.clone()]
                    .iter()
                    .any(Cell::is_wet)
            })
    }

    /// Pigment, wetness and thickness of every cell, row by row: all are times the thickness.
    pub fn texels(&self) -> impl Iterator<Item = [f32; 4]> + '_ {
        self.cells
            .iter()
            .map(|cell| [cell.pitch, cell.heat, cell.wetness, cell.thickness])
    }

    #[cfg(test)]
    fn sum(&self) -> f32 {
        self.cells.iter().map(|cell| cell.thickness).sum()
    }

    #[cfg(test)]
    pub fn at(&self, x: f64, y: f64) -> f32 {
        self.cells[(y / CELL) as usize * self.columns + (x / CELL) as usize].thickness
    }
}

#[cfg(test)]
#[path = "film_tests.rs"]
mod tests;

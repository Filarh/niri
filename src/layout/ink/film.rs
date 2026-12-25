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
/// Thickness that isn't worth moving.
const TRACE: f32 = 0.003;
/// Drag across the strokes of the canvas, per second.
const LANES: f32 = 12.;
/// Part of the speed that paint keeps as it turns into a lane.
const TURNS: f32 = 0.95;
/// Fastest that paint gets, in logical pixels per second.
pub const FASTEST: f64 = 950.;
/// Part of a cell that paint moves at once at most.
const LEAP: f32 = 0.7;
/// Most times that it does so per frame: paint that is even faster gets a bit less far.
const MOST_STEPS: f32 = 8.;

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
        Self::from(<[f32; 8]>::from(*self).map(|all| all * part))
    }

    fn add(&mut self, other: &Self) {
        let mut sum = <[f32; 8]>::from(*self);
        for (sum, other) in sum.iter_mut().zip(<[f32; 8]>::from(*other)) {
            *sum += other;
        }
        *self = Self::from(sum);
    }

    fn velocity(&self) -> [f32; 2] {
        self.run.map(|run| run / self.thickness)
    }

    fn is_wet(&self) -> bool {
        self.thickness > 0.
    }
}

// As one array, all of it is computed at once.
impl From<Cell> for [f32; 8] {
    fn from(cell: Cell) -> Self {
        let ([u, v], [x, y]) = (cell.run, cell.drain);
        [
            cell.thickness,
            u,
            v,
            x,
            y,
            cell.pitch,
            cell.heat,
            cell.wetness,
        ]
    }
}

impl From<[f32; 8]> for Cell {
    fn from([thickness, u, v, x, y, pitch, heat, wetness]: [f32; 8]) -> Self {
        Self {
            thickness,
            run: [u, v],
            drain: [x, y],
            pitch,
            heat,
            wetness,
        }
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
    /// The cells with paint: all others are 0, and cost nothing.
    wet: Vec<usize>,
    /// The cells after the next step. These are 0 as well where it's dry.
    next: Vec<Cell>,
    /// Where paint can be.
    open: Vec<bool>,
    /// The canvas that the above is for.
    canvas: Visible,
}

/// What is left of 1 after decaying by `x`: close to `exp(-x)`, for a fraction of its cost.
fn decay(x: f32) -> f32 {
    1. / (1. + x + x * x * 0.5)
}

/// How much of the paint is free to run, rather than held by the canvas.
fn loose(thickness: f32) -> f32 {
    (1. - STAINS / thickness).max(0.)
}

fn length(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

fn middle(x: usize, y: usize) -> Point<f64, Logical> {
    Point::from((x as f64 + 0.5, y as f64 + 0.5)).upscale(CELL)
}

impl Film {
    pub fn is_empty(&self) -> bool {
        self.wet.is_empty()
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
        let open = std::mem::take(&mut self.open);
        self.keep_wet(|i, _| open[i]);
        self.open = open;
    }

    /// Lets go of the paint in cells that aren't kept.
    fn keep_wet(&mut self, mut keep: impl FnMut(usize, &mut Cell) -> bool) {
        let (cells, next) = (&mut self.cells, &mut self.next);
        self.wet.retain(|&i| {
            let kept = keep(i, &mut cells[i]);
            if !kept {
                cells[i] = Cell::default();
                next[i] = Cell::default();
            }
            kept
        });
    }

    /// Goes over the open cells in a circle, with how far they are from the center, and how close
    /// relative to the radius, from 1 to 0.
    fn within(
        &mut self,
        center: Point<f64, Logical>,
        radius: f64,
        mut each: impl FnMut(&mut Cell, Point<f64, Logical>, f64),
    ) {
        let touched = |center: f64, count: usize| {
            let from = ((center - radius) / CELL - 0.5).ceil().max(0.);
            let to = ((center + radius) / CELL + 0.5).floor().max(0.);
            from as usize..(to as usize).min(count)
        };
        for y in touched(center.y, self.rows) {
            for x in touched(center.x, self.columns) {
                let i = y * self.columns + x;
                let off = middle(x, y) - center;
                let near = 1. - (off.x * off.x + off.y * off.y) / (radius * radius);
                if near > 0. && self.open[i] {
                    let cell = &mut self.cells[i];
                    let was_wet = cell.is_wet();
                    each(cell, off, near);
                    if !was_wet && cell.is_wet() {
                        self.wet.push(i);
                    }
                }
            }
        }
    }

    pub fn pour(&mut self, pour: &Pour) {
        let Pigment { pitch, heat } = pour.pigment;
        let velocity = [pour.velocity.x as f32, pour.velocity.y as f32];
        let drains = [pour.drains.x as f32, pour.drains.y as f32];
        // Even the finest reaches one cell.
        self.within(pour.pos, pour.radius.max(CELL) * 1.3, |cell, _, near| {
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
        let dt = dt as f32;
        let fastest = self.slow_down(dt, size, grooves);
        if self.is_empty() {
            return;
        }
        // What the pressure can add to that.
        let fastest = fastest + PRESSURE.sqrt();
        let steps = (fastest * dt / (LEAP * CELL as f32))
            .ceil()
            .clamp(1., MOST_STEPS);
        for _ in 0..steps as usize {
            self.push(dt / steps);
            self.run(dt / steps);
        }
    }

    /// Lets the canvas slow the paint down, and part of it evaporate. Returns how fast it still is.
    fn slow_down(
        &mut self,
        dt: f32,
        size: Size<f64, Logical>,
        grooves: Option<(&Grooves, f64)>,
    ) -> f32 {
        let mut fastest = 0f32;
        let columns = self.columns;
        self.keep_wet(|i, cell| {
            let thickness = cell.thickness;
            let drag = DRAG as f32 + STICKS / (thickness * thickness);
            let [mut u, mut v] = cell.velocity();
            u += cell.drain[0] / thickness * DRAINS * dt;
            v += cell.drain[1] / thickness * DRAINS * dt;

            if let Some((grooves, winding)) = grooves {
                let heading = Point::from((f64::from(u), f64::from(v)));
                if let Some((along, clear)) =
                    grooves.along(size, middle(i % columns, i / columns), heading)
                {
                    let (a, b) = (along.x as f32, along.y as f32);
                    let ahead = u * a + v * b;
                    let aside = v * a - u * b;
                    let across = aside * decay(LANES * (winding * clear) as f32 * dt);
                    // It turns into the lane, rather than only being held up by its sides.
                    let held_up = length(ahead, aside) - length(ahead, across);
                    let along = ahead + held_up * TURNS;
                    u = along * a - across * b;
                    v = along * b + across * a;
                }
            }
            let velocity = [u, v].map(|v| v * decay(drag * dt));
            let speed = length(velocity[0], velocity[1]);
            fastest = fastest.max(speed);

            // What only stains the canvas stays, however much pulls at it.
            let still = RUNS / (RUNS + speed * loose(thickness)) * dt;
            let mut left = cell.part(decay(THINS * still));
            left.run = velocity.map(|v| v * left.thickness);
            left.wetness *= decay(DRIES * still);
            *cell = left;
            left.thickness > STAINS && left.wetness > DRY * left.thickness
        });
        fastest
    }

    /// Paint pushes from where it's thick to where it's thin, and draws itself together where it's
    /// too thin for that.
    fn push(&mut self, dt: f32) {
        let pressure = |thickness: f32| thickness * (thickness * 0.5 - COHERES);
        let factor = -PRESSURE * dt / (2. * CELL as f32);
        let most = FASTEST as f32;
        for &i in &self.wet {
            let (x, y) = (i % self.columns, i / self.columns);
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

    /// Everything goes where it's going.
    fn run(&mut self, dt: f32) {
        let (columns, rows) = (self.columns, self.rows);
        for &i in &self.wet {
            self.next[i] = self.cells[i];
        }

        let far = dt / CELL as f32;
        for n in 0..self.wet.len() {
            let i = self.wet[n];
            let cell = self.cells[i];
            if cell.thickness <= STAINS {
                continue;
            }
            let (x, y) = (i % columns, i / columns);
            let loose = loose(cell.thickness);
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
                    // It runs up against what isn't open, and settles there.
                    Some(to) if !self.open[to] => {
                        self.next[i].run[axis] -= cell.run[axis];
                        self.next[i].drain[axis] -= cell.drain[axis];
                    }
                    // Too little to ever show would only wet more and more cells.
                    _ if part * cell.thickness < TRACE => (),
                    to => {
                        self.next[i].add(&cell.part(-part));
                        // Off the canvas otherwise.
                        if let Some(to) = to {
                            if !self.next[to].is_wet() {
                                self.wet.push(to);
                            }
                            self.next[to].add(&cell.part(part));
                        }
                    }
                }
            }
        }
        std::mem::swap(&mut self.cells, &mut self.next);
    }

    /// Everything that the paint can touch.
    pub fn areas(&self) -> Vec<Rectangle<f64, Logical>> {
        let (columns, rows) = (self.columns.div_ceil(BLOCK), self.rows.div_ceil(BLOCK));
        let mut blocks = vec![false; columns * rows];
        for &i in &self.wet {
            let (x, y) = (i % self.columns, i / self.columns);
            blocks[y / BLOCK * columns + x / BLOCK] = true;
        }

        let block = BLOCK as f64 * CELL;
        // The paint is smoothed out over the cells around it.
        let more = CREEP + CELL;
        let mut areas = Vec::new();
        for (y, row) in blocks.chunks_exact(columns.max(1)).enumerate() {
            let mut x = 0;
            for run in row.chunk_by(|a, b| a == b) {
                if run[0] {
                    let loc = Point::from((x as f64, y as f64)).upscale(block);
                    let size = Size::from((run.len() as f64 * block, block));
                    areas.push(Rectangle::new(
                        loc - Point::from((more, more)),
                        size + Size::from((more * 2., more * 2.)),
                    ));
                }
                x += run.len();
            }
        }
        areas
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

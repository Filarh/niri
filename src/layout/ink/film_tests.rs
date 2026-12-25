use super::*;

const DT: f64 = 1. / 24.;

fn size() -> Size<f64, Logical> {
    Size::from((1200., 640.))
}

fn film(covers: &[Rectangle<f64, Logical>]) -> Film {
    let mut film = Film::default();
    let view = Rectangle::from_size(size());
    film.set_canvas(size(), &Visible::new(view, covers.iter().copied()));
    film
}

fn gush(x: f64, y: f64, speed: f64) -> Pour {
    Pour {
        pos: Point::from((x, y)),
        radius: 30.,
        velocity: Point::from((speed, 0.)),
        drains: Point::default(),
        thickness: 2.,
        pigment: Pigment {
            pitch: 0.25,
            heat: 0.5,
        },
    }
}

fn advance(film: &mut Film, steps: usize, grooves: Option<&Grooves>) {
    for _ in 0..steps {
        film.advance(DT, size(), grooves.map(|grooves| (grooves, 1.)));
        check_wet(film);
    }
}

#[test]
fn between_two_windows_paint_runs_along_the_gap() {
    // Ten pixels apart, and forty.
    for gap in [10., 40.] {
        let covers = [(0., 600.), (600. + gap, 600. - gap)]
            .map(|(x, w)| Rectangle::new(Point::from((x, 0.)), Size::from((w, 640.))));
        let mut film = film(&covers);
        film.pour(&gush(600. + gap / 2., 320., 300.));
        let poured = film.sum();
        advance(&mut film, 4, None);
        // It goes up and down there, and none gets lost.
        let (x, y) = wet(&film);
        assert!(y.0 < 34 && y.1 > 46, "{y:?}");
        assert!(film.sum() > poured * 0.8);
        assert!(x.1 as f64 * CELL < 600. + gap + 2. * CELL);
    }
}

/// First and last column and row with paint.
fn wet(film: &Film) -> ((usize, usize), (usize, usize)) {
    let ends = |of: &dyn Fn(usize) -> usize| {
        let all = film.wet.iter().map(|i| of(*i));
        (all.clone().min().unwrap(), all.max().unwrap())
    };
    (ends(&|i| i % film.columns), ends(&|i| i / film.columns))
}

/// The list of wet cells is all of them, each once.
fn check_wet(film: &Film) {
    let mut listed = film.wet.clone();
    listed.sort_unstable();
    let cells = film.cells.iter().enumerate();
    let wet: Vec<_> = cells
        .filter(|(_, cell)| cell.is_wet())
        .map(|(i, _)| i)
        .collect();
    assert_eq!(listed, wet);
}

/// Strokes that rise as told, on a grid of 150 by 80.
fn strokes(height: impl Fn(f32, f32) -> f32) -> Grooves {
    let heights: Vec<_> = (0..150 * 80)
        .map(|i| height((i % 150) as f32, (i / 150) as f32).sin() * 0.5 + 0.5)
        .collect();
    Grooves::from_heights(150, &heights)
}

#[test]
fn paint_is_only_moved_and_keeps_its_color() {
    let mut film = film(&[]);
    film.pour(&gush(400., 320., 300.));
    let before = film.sum();
    film.push(0.01);
    film.run(0.01);
    assert!((film.sum() - before).abs() < before * 1e-4);
    for cell in film.cells.iter().filter(|cell| cell.is_wet()) {
        assert!((cell.pitch / cell.thickness - 0.25).abs() < 1e-3);
        assert!(cell.thickness.is_finite());
    }
}

#[test]
fn what_is_pushed_runs_and_everything_dries() {
    let mut film = film(&[]);
    film.pour(&gush(200., 320., 600.));
    advance(&mut film, 12, None);
    assert!(film.at(420., 320.) > THIN);
    assert!(!film.areas().is_empty());
    let mut steps = 0;
    while !film.is_empty() {
        advance(&mut film, 1, None);
        steps += 1;
        assert!(steps < 24 * 8);
    }
    assert!(film.areas().is_empty());
}

#[test]
fn paint_that_drains_runs_off_the_canvas() {
    let farthest = |drains: f64| {
        let mut film = film(&[]);
        film.pour(&Pour {
            drains: Point::from((drains, 0.)),
            thickness: 4.,
            ..gush(400., 320., 300.)
        });
        let mut farthest = 0;
        while !film.is_empty() {
            farthest = farthest.max(wet(&film).0 .1);
            advance(&mut film, 1, None);
        }
        farthest
    };
    let (drains, stays) = (farthest(1.), farthest(0.));
    assert_eq!(drains, 149);
    assert!(stays < 110, "{stays}");
}

#[test]
fn paint_follows_the_strokes_and_parts_where_they_do() {
    // They go down to the right.
    let down = strokes(|x, y| (y - x) * 1.1);
    let mut one = film(&[]);
    one.pour(&gush(300., 200., 500.));
    advance(&mut one, 14, Some(&down));
    let height = |film: &Film| {
        let sum = |weight: &dyn Fn(usize) -> f32| -> f32 {
            let cells = film.cells.iter().enumerate();
            cells
                .map(|(i, cell)| cell.thickness * weight(i / film.columns))
                .sum()
        };
        sum(&|y| y as f32 * CELL as f32) / sum(&|_| 1.)
    };
    assert!(height(&one) > 240., "{}", height(&one));

    // They go apart from the middle.
    let apart = strokes(|x, y| ((y - 40.).abs() - (x - 40.).max(0.) * 0.8) * 1.1);
    let mut two = film(&[]);
    two.pour(&gush(300., 320., 600.));
    advance(&mut two, 18, Some(&apart));
    let column = |y: usize| -> f32 {
        let row = &two.cells[y * two.columns..][..two.columns];
        row[52..].iter().map(|cell| cell.thickness).sum()
    };
    let (up, middle, down) = (
        (0..36).map(column).sum::<f32>(),
        (39..41).map(column).sum::<f32>(),
        (44..80).map(column).sum::<f32>(),
    );
    assert!(up > middle && down > middle, "{up} {middle} {down}");
}

#[test]
fn paint_goes_around_as_told_and_stays() {
    let mut film = film(&[]);
    let center = Point::from((600., 320.));
    let whirl = Whirl {
        center,
        radius: 60.,
        speed: 120.,
    };
    for _ in 0..48 {
        film.pour(&gush(600., 280., 0.));
        film.whirl(DT, &whirl);
        advance(&mut film, 1, None);
    }
    let i = 40 * film.columns + 78;
    let [_, v] = film.cells[i].velocity();
    assert!(v > 20., "{v}");
    assert!(film.at(600., 320.) > THIN && film.at(600., 520.) < THIN);
}

#[test]
fn covered_paint_is_gone_and_none_gets_under_there() {
    let cover = Rectangle::new(Point::from((480., 0.)), Size::from((720., 640.)));
    let mut film = film(&[cover]);
    film.pour(&gush(380., 320., 600.));
    advance(&mut film, 12, None);
    assert!(film.at(450., 320.) > 0.);
    assert_eq!(film.at(520., 320.), 0.);
    film.set_canvas(size(), &Visible::default());
    advance(&mut film, 1, None);
    assert!(film.is_empty());
}

#[test]
fn the_pointer_drags_only_what_is_near() {
    let mut film = film(&[]);
    film.pour(&gush(200., 320., 0.));
    film.pour(&gush(900., 320., 0.));
    film.stir(Point::from((180., 320.)), Point::from((200., 320.)));
    let speed = |x: usize| film.cells[40 * film.columns + x].velocity()[0];
    assert!(speed(25) > 20.);
    assert_eq!(speed(112), 0.);
}

#[test]
fn after_a_long_pause_everything_is_dry_at_once() {
    let mut film = film(&[]);
    let long = std::time::Duration::MAX.as_secs_f64();
    film.advance(long, size(), None);
    film.pour(&gush(400., 320., 600.));
    film.advance(long, size(), None);
    assert!(film.is_empty());
}

#[test]
fn paint_that_cannot_drain_dries_too() {
    // Into a window, and into the corner between two.
    let right = Rectangle::new(Point::from((480., 0.)), Size::from((720., 640.)));
    let below = Rectangle::new(Point::from((0., 400.)), Size::from((480., 240.)));
    for covers in [&[right][..], &[right, below]] {
        let mut film = film(covers);
        film.pour(&Pour {
            drains: Point::from((0.8, 0.6)),
            thickness: 4.,
            ..gush(420., 340., 300.)
        });
        let mut steps = 0;
        while !film.is_empty() {
            advance(&mut film, 1, None);
            steps += 1;
            assert!(steps < 24 * 5, "{} cells", film.wet.len());
        }
    }
}

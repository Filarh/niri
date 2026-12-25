use smithay::utils::Size;

use super::*;

const DT: f64 = 1. / 24.;

fn window() -> Rectangle<f64, Logical> {
    Rectangle::new(Point::from((400., 200.)), Size::from((400., 300.)))
}

fn note(id: u32, pitch: f64, strength: f64) -> LevelNote {
    LevelNote {
        id,
        pitch,
        strength,
    }
}

struct Stage {
    source: Source,
    film: Film,
    gushes: u32,
    serial: u32,
    visible: Visible,
    measure: Measure,
    placement: Placement,
}

impl Stage {
    fn new(view: (f64, f64)) -> Self {
        Self {
            source: Source::default(),
            film: Film::default(),
            gushes: 0,
            serial: 0,
            visible: Visible::new(Rectangle::from_size(Size::from(view)), [window()]),
            measure: Measure {
                size: 34.,
                reach: 260.,
                farthest: f64::MAX,
                amount: 1.,
                speed: 1.,
            },
            placement: Placement {
                by_room: true,
                flipped: false,
            },
        }
    }

    fn step(&mut self, news: bool, notes: &[LevelNote], hits: [Hit; HITS]) {
        self.serial += u32::from(news);
        let sound = Sound {
            serial: self.serial,
            notes,
            hits,
        };
        let size = Size::from((1200., 700.));
        self.film.set_canvas(size, &self.visible);
        self.film.advance(DT * self.measure.speed, size, None);
        let mut to = Spill {
            film: &mut self.film,
            gushes: &mut self.gushes,
            canvas: &self.visible,
            measure: self.measure,
            placement: self.placement,
        };
        self.source.spill(DT, window(), sound, &mut to);
    }

    /// How much wet paint there is, and its middle.
    fn paint(&self) -> (f64, Point<f64, Logical>) {
        self.paint_if(|_| true)
    }

    fn paint_if(&self, counts: impl Fn(f32) -> bool) -> (f64, Point<f64, Logical>) {
        let (columns, _) = self.film.size();
        let (mut sum, mut middle) = (0., Point::default());
        for (i, [pitch, _, wetness, thickness]) in self.film.texels().enumerate() {
            if thickness > 0. && counts(pitch / thickness) {
                let pos = Point::from(((i % columns) as f64, (i / columns) as f64)).upscale(8.);
                sum += f64::from(wetness);
                middle += pos.upscale(f64::from(wetness));
            }
        }
        (sum, middle.downscale(sum.max(1e-9)))
    }
}

#[test]
fn a_note_is_there_for_as_long_as_it_holds_on_and_not_much_longer() {
    let mut stage = Stage::new((1200., 700.));
    stage.step(true, &[], Default::default());
    assert!(stage.film.is_empty());
    let mut held = Vec::new();
    for _ in 0..120 {
        stage.step(true, &[note(5, 50., 0.7)], Default::default());
        held.push(stage.paint().0);
    }
    // It neither dries up nor piles up.
    assert!(
        held[119] > held[40] * 0.6 && held[119] < held[40] * 1.7,
        "{held:?}"
    );
    stage.step(true, &[], Default::default());
    assert!(!stage.source.has_news(stage.serial));
    for _ in 0..30 {
        stage.step(true, &[], Default::default());
    }
    assert!(stage.paint().0 < held[119] * 0.35, "{}", stage.paint().0);
}

#[test]
fn a_held_note_stays_next_to_the_window() {
    let mut stage = Stage::new((1200., 700.));
    for _ in 0..90 {
        stage.step(true, &[note(4, 60., 0.6)], Default::default());
    }
    let grown = Rectangle::new(Point::from((280., 80.)), Size::from((640., 540.)));
    assert!(grown.contains(stage.paint().1));
}

#[test]
fn a_sound_without_news_is_over_soon() {
    let mut stage = Stage::new((1200., 700.));
    stage.step(true, &[note(5, 50., 0.7)], Default::default());
    for _ in 0..12 {
        stage.step(false, &[note(5, 50., 0.7)], Default::default());
    }
    assert!(!stage.source.has_news(stage.serial));
}

#[test]
fn the_speed_of_the_paint_does_not_end_a_sound() {
    for speed in [0.2, 1., 4.] {
        let mut stage = Stage::new((1200., 700.));
        stage.measure.speed = speed;
        stage.step(true, &[note(5, 50., 0.7)], Default::default());
        // About a quarter of a second.
        for _ in 0..(0.25 / DT) as usize {
            stage.step(false, &[note(5, 50., 0.7)], Default::default());
        }
        assert!(stage.source.has_news(stage.serial));
        assert!(stage.paint().0 > 0.);
    }
}

#[test]
fn paint_goes_to_the_side_as_the_pitch_does() {
    let middle = |bend: f64| {
        let mut stage = Stage::new((1200., 700.));
        for i in 0..5 {
            let pitch = 60. + bend * f64::from(i);
            stage.step(true, &[note(5, pitch, 0.6)], Default::default());
        }
        stage.paint().1
    };
    let (still, up, down) = (middle(0.), middle(0.7), middle(-0.7));
    let apart = |a: Point<f64, Logical>, b: Point<f64, Logical>| (a.x - b.x).hypot(a.y - b.y);
    assert!(apart(still, up) > 6. && apart(up, down) > apart(still, up));
}

#[test]
fn the_same_hit_is_not_taken_twice() {
    let mut stage = Stage::new((1200., 700.));
    let hits = [
        Hit {
            count: 1,
            strength: 0.9,
        },
        Hit::default(),
        Hit::default(),
    ];
    stage.step(true, &[], hits);
    let once = stage.paint().0;
    stage.step(true, &[], hits);
    assert!(once > 0. && stage.paint().0 <= once * 1.0001);
    assert_eq!(stage.gushes, 1);
}

#[test]
fn everything_comes_out_of_the_side_with_room_from_bass_to_highs() {
    // Only on the left.
    for flipped in [false, true] {
        let mut stage = Stage::new((810., 510.));
        stage.visible = Visible::new(
            Rectangle::from_size(Size::from((810., 510.))),
            [window(), Rectangle::from_size(Size::from((810., 195.)))],
        );
        stage.placement.flipped = flipped;
        stage.step(
            true,
            &[note(1, 40., 0.5), note(2, 80., 0.5)],
            Default::default(),
        );
        let low = stage.paint_if(|pitch| pitch < 0.5);
        let high = stage.paint_if(|pitch| pitch > 0.5);
        assert!(low.0 > 0. && high.0 > 0.);
        assert!(low.1.x < 460. && high.1.x < 460.);
        assert_eq!(low.1.y > high.1.y, !flipped);
    }
}

#[test]
fn nothing_comes_out_where_it_cannot_be_seen() {
    let mut stage = Stage::new((1200., 700.));
    stage.visible = Visible::default();
    let hit = Hit {
        count: 1,
        strength: 1.,
    };
    stage.step(true, &[note(1, 60., 1.)], [hit; HITS]);
    assert!(stage.film.is_empty());
}

#[test]
fn in_a_narrow_gap_a_sound_runs_along_it() {
    for gap in [10., 50.] {
        let mut stage = Stage::new((1200., 700.));
        // Only the gap on the right is open.
        let open = Rectangle::new(Point::from((800., 0.)), Size::from((gap, 700.)));
        stage.visible = Visible::new(open, []);
        for _ in 0..24 {
            stage.step(true, &[note(1, 60., 0.8)], Default::default());
        }
        let (columns, _) = stage.film.size();
        let (first, last) = stage
            .film
            .texels()
            .enumerate()
            .filter(|(_, texel)| texel[3] > 0.15)
            .map(|(i, _)| i / columns)
            .fold((usize::MAX, 0), |a, y| (a.0.min(y), a.1.max(y)));
        assert!(last - first > 25, "{gap}: {first} {last}");
    }
}

use niri_ipc::LevelNote;

use super::*;

/// Plays a window for a number of steps, at `from` milliseconds; returns when it stopped.
fn play(
    ink: &mut Ink,
    source: &mut Source,
    from: u64,
    steps: u64,
    notes: &[LevelNote],
    window: Rectangle<f64, Logical>,
    covers: &[Rectangle<f64, Logical>],
) -> u64 {
    for i in 0..steps {
        let mut players = [Player {
            source: &mut *source,
            geometry: window,
            covers: covers.to_vec(),
            sound: Sound {
                serial: (from + i) as u32 + 1,
                notes,
                hits: Default::default(),
            },
        }];
        let now = Duration::from_millis(1000 + from + i * 42);
        let view = Size::from((1000., 600.));
        ink.update(&LevelMeter::default(), now, view, None, &mut players);
    }
    from + steps * 42
}

fn note() -> [LevelNote; 1] {
    [LevelNote {
        id: 1,
        pitch: 60.,
        strength: 0.9,
    }]
}

fn window() -> Rectangle<f64, Logical> {
    Rectangle::new(Point::from((300., 150.)), Size::from((400., 300.)))
}

#[test]
fn a_window_over_everything_leaves_nothing_to_paint() {
    let view = Rectangle::from_size(Size::from((1000., 600.)));
    let mut ink = Ink::new();
    play(
        &mut ink,
        &mut Source::default(),
        0,
        10,
        &note(),
        view,
        &[view],
    );
    assert!(!ink.is_wet());
}

#[test]
fn paint_goes_on_behind_a_translucent_window_only() {
    let other = Rectangle::new(Point::from((710., 0.)), Size::from((290., 600.)));
    let gets_there = |covers: &[Rectangle<f64, Logical>]| {
        let mut ink = Ink::new();
        let mut source = Source::default();
        let config = LevelMeter::default();
        assert!(config.reach > 100.);
        let left = Rectangle::new(Point::from((0., 0.)), Size::from((700., 600.)));
        let mut covers = covers.to_vec();
        covers.push(left);
        play(&mut ink, &mut source, 0, 12, &note(), left, &covers);
        (0..60).any(|y| ink.film.at(764., f64::from(y) * 10.) > 0.)
    };
    assert!(gets_there(&[]));
    assert!(!gets_there(&[other]));
}

#[test]
fn paint_dries_after_the_music_and_a_long_pause_clears_it() {
    let mut ink = Ink::new();
    let mut source = Source::default();
    let covers = [window()];
    let now = play(&mut ink, &mut source, 0, 20, &note(), window(), &covers);
    assert!(ink.is_wet());
    let now = play(&mut ink, &mut source, now, 200, &[], window(), &covers);
    assert!(!ink.is_wet());

    let now = play(&mut ink, &mut source, now, 20, &note(), window(), &covers);
    assert!(ink.is_wet());
    play(
        &mut ink,
        &mut source,
        now + 60_000,
        1,
        &[],
        window(),
        &covers,
    );
    assert!(!ink.is_wet());
}

#[test]
fn without_any_paint_it_is_paused_and_what_there_is_runs_out() {
    let mut config = LevelMeter::default();
    let mut ink = Ink::new();
    let mut source = Source::default();
    let covers = [window()];
    play(&mut ink, &mut source, 0, 20, &note(), window(), &covers);
    config.amount = 0.;
    for i in 0..200 {
        let notes = note();
        let mut players = [Player {
            source: &mut source,
            geometry: window(),
            covers: covers.to_vec(),
            sound: Sound {
                serial: 5000 + i,
                notes: &notes,
                hits: Default::default(),
            },
        }];
        let now = Duration::from_millis(2000 + u64::from(i) * 42);
        let view = Size::from((1000., 600.));
        ink.update(&config, now, view, None, &mut players);
    }
    assert!(!ink.is_wet());
}

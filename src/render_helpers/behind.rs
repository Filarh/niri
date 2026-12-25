//! What's behind the framebuffer effects of the output being rendered.
//!
//! The damage tracker also asks effects to compute themselves again when nothing behind them has
//! changed, e.g. when an element goes away elsewhere, or when an overlapping effect in front did.
//! Two overlapping effects that catch up in turns would even keep each other busy forever.

use std::cell::RefCell;

use smithay::backend::renderer::element::{Element, Id};
use smithay::backend::renderer::utils::CommitCounter;
use smithay::utils::{Buffer, Physical, Rectangle, Scale, Transform};

thread_local! {
    /// The effects of the output being rendered, front to back.
    static EFFECTS: RefCell<Vec<Effect>> = const { RefCell::new(Vec::new()) };
}

#[derive(Debug)]
struct Effect {
    id: Id,
    /// Where anything can change what the effect shows: behind it, and behind the effects there.
    area: Rectangle<i32, Physical>,
    behind: Scene,
}

/// Everything behind an effect, front to back. The same scene always looks the same.
#[derive(Debug, Default, PartialEq)]
pub struct Scene(Vec<Layer>);

/// What the damage tracker tells changes of an element by.
#[derive(Debug, PartialEq)]
struct Layer {
    id: Id,
    commit: CommitCounter,
    geometry: Rectangle<i32, Physical>,
    src: Rectangle<f64, Buffer>,
    transform: Transform,
    alpha: f32,
}

/// Starts over for the output that is about to be rendered.
pub fn clear() {
    EFFECTS.with_borrow_mut(Vec::clear);
}

/// Notes an element on the output being rendered; call front to back.
pub fn add(elem: &impl Element, scale: Scale<f64>) {
    let is_effect = elem.is_framebuffer_effect();
    EFFECTS.with_borrow_mut(|effects| {
        if effects.is_empty() && !is_effect {
            return;
        }

        let geometry = elem.geometry(scale);
        for effect in effects.iter_mut() {
            if !effect.area.overlaps(geometry) {
                continue;
            }
            effect.behind.0.push(Layer {
                id: elem.id().clone(),
                commit: elem.current_commit(),
                geometry,
                src: elem.src(),
                transform: elem.transform(),
                alpha: elem.alpha(),
            });
            if is_effect {
                effect.area = effect.area.merge(geometry);
            }
        }

        if is_effect {
            effects.push(Effect {
                id: elem.id().clone(),
                area: geometry,
                behind: Scene::default(),
            });
        }
    });
}

/// Takes what's behind an effect; call while drawing it.
///
/// Returns `None` if it's not known, e.g. because the effect is there more than once.
pub fn take(id: &Id) -> Option<Scene> {
    EFFECTS.with_borrow_mut(|effects| {
        let mut same = (0..effects.len()).filter(|i| effects[*i].id == *id);
        let index = same.next().filter(|_| same.next().is_none())?;
        Some(effects.swap_remove(index).behind)
    })
}

#[cfg(test)]
mod tests {
    use smithay::utils::{Point, Size};

    use super::*;

    struct Fake {
        id: Id,
        commit: usize,
        geometry: Rectangle<i32, Physical>,
        effect: bool,
    }

    impl Fake {
        fn new(x: i32, width: i32, effect: bool) -> Self {
            let geometry = Rectangle::new(Point::from((x, 0)), Size::from((width, 10)));
            Self {
                id: Id::new(),
                commit: 0,
                geometry,
                effect,
            }
        }
    }

    impl Element for Fake {
        fn id(&self) -> &Id {
            &self.id
        }

        fn current_commit(&self) -> CommitCounter {
            self.commit.into()
        }

        fn src(&self) -> Rectangle<f64, Buffer> {
            Rectangle::from_size(Size::from((1., 1.)))
        }

        fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
            self.geometry
        }

        fn is_framebuffer_effect(&self) -> bool {
            self.effect
        }
    }

    fn behind(front_to_back: &[&Fake], effect: &Fake) -> Option<Scene> {
        clear();
        for elem in front_to_back {
            add(*elem, Scale::from(1.));
        }
        take(&effect.id)
    }

    #[test]
    fn only_what_is_behind_counts() {
        let mut front = Fake::new(0, 100, true);
        let effect = Fake::new(0, 50, true);
        let mut beside = Fake::new(60, 40, false);
        let mut below = Fake::new(40, 40, false);

        let before = behind(&[&front, &effect, &beside, &below], &effect).unwrap();
        front.commit += 1;
        beside.commit += 1;
        let after = behind(&[&front, &effect, &beside, &below], &effect).unwrap();
        assert_eq!(before, after);

        below.commit += 1;
        let after = behind(&[&front, &effect, &beside, &below], &effect).unwrap();
        assert_ne!(before, after);
        assert_ne!(before, behind(&[&front, &effect], &effect).unwrap());
    }

    #[test]
    fn what_is_behind_an_effect_behind_counts_too() {
        let front = Fake::new(0, 50, true);
        let back = Fake::new(40, 60, true);
        let mut below = Fake::new(80, 10, false);

        let before = behind(&[&front, &back, &below], &front).unwrap();
        below.commit += 1;
        assert_ne!(before, behind(&[&front, &back, &below], &front).unwrap());
    }

    #[test]
    fn effects_shown_twice_are_not_known() {
        let effect = Fake::new(0, 50, true);
        assert!(behind(&[&effect, &effect], &effect).is_none());
        assert!(behind(&[], &effect).is_none());
    }
}

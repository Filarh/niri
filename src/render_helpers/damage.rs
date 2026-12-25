use smithay::backend::renderer::element::{Element, Id, RenderElement};
use smithay::backend::renderer::utils::{CommitCounter, DamageBag, DamageSet, DamageSnapshot};
use smithay::backend::renderer::Renderer;
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Logical, Physical, Rectangle, Scale, Size};

/// Something invisible that only gets what's behind it redrawn.
#[derive(Debug)]
pub struct ExtraDamage {
    id: Id,
    damage: DamageBag<i32, Physical>,
}

#[derive(Debug, Clone)]
pub struct ExtraDamageElement {
    id: Id,
    damage: DamageSnapshot<i32, Physical>,
    geometry: Rectangle<f64, Logical>,
}

impl ExtraDamage {
    pub fn new() -> Self {
        Self {
            id: Id::new(),
            damage: DamageBag::default(),
        }
    }

    pub fn damage_all(&mut self) {
        self.damage.reset();
    }

    /// Damages a part, relative to the geometry that this is rendered with.
    pub fn damage(&mut self, part: Rectangle<i32, Physical>) {
        self.damage.add([part]);
    }

    pub fn render(&self, geometry: Rectangle<f64, Logical>) -> ExtraDamageElement {
        ExtraDamageElement {
            id: self.id.clone(),
            damage: self.damage.snapshot(),
            geometry,
        }
    }
}

impl Default for ExtraDamage {
    fn default() -> Self {
        Self::new()
    }
}

impl Element for ExtraDamageElement {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.damage.current_commit()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        Rectangle::from_size(Size::from((1., 1.)))
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.geometry.to_physical_precise_up(scale)
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.damage.damage_since(commit).unwrap_or_else(|| {
            DamageSet::from_slice(&[Rectangle::from_size(self.geometry(scale).size)])
        })
    }
}

impl<R: Renderer> RenderElement<R> for ExtraDamageElement {
    fn draw(
        &self,
        _frame: &mut R::Frame<'_, '_>,
        _src: Rectangle<f64, Buffer>,
        _dst: Rectangle<i32, Physical>,
        _damage: &[Rectangle<i32, Physical>],
        _opaque_regions: &[Rectangle<i32, Physical>],
        _cache: Option<&UserDataMap>,
    ) -> Result<(), R::Error> {
        Ok(())
    }
}

#[derive(Default)]
pub struct Review {
    selected: Vec<bool>,
}

impl Review {
    pub fn new(count: usize) -> Self {
        Self {
            selected: vec![false; count],
        }
    }

    pub fn extend(&mut self, count: usize) {
        self.selected.resize(self.selected.len() + count, false);
    }

    pub fn toggle(&mut self, id: usize) {
        if let Some(selected) = self.selected.get_mut(id) {
            *selected = !*selected;
        }
    }

    pub fn selected(&self, id: usize) -> bool {
        self.selected.get(id).copied().unwrap_or(false)
    }

    pub fn export(&self) -> Option<Vec<usize>> {
        let ids: Vec<_> = self
            .selected
            .iter()
            .enumerate()
            .filter_map(|(id, &selected)| selected.then_some(id))
            .collect();
        (!ids.is_empty()).then_some(ids)
    }
}

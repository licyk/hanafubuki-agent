use super::*;

pub(super) struct Search {
    pub(super) text: String,
    pub(super) hits: HashSet<TrajectoryKey>,
    pub(super) seeking: bool,
}

impl View {
    pub(crate) fn paste_search(&mut self, text: &str) -> bool {
        if self.help.is_some() {
            return false;
        }
        if let Some(query) = self.editing.as_mut() {
            query.extend(text.chars().filter(|c| !c.is_control()));
            return true;
        }
        false
    }

    pub(super) fn start_search(&mut self, text: String) {
        self.follow = false;
        self.detail = None;
        self.loading = None;
        self.editing = None;
        self.search = Some(Search {
            text: text.clone(),
            hits: HashSet::new(),
            seeking: true,
        });
        self.find(text);
    }

    pub(super) fn stop_search(&mut self) {
        self.loading = None;
        self.search = None;
        self.editing = None;
        self.invalidate();
    }

    pub(super) fn next_hit(&mut self, older: bool) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let current = self.visible.get(self.selected).copied();
        let hit = |i: &usize| search.hits.contains(&self.entries[*i].row.key);
        let next = if older {
            (0..current.unwrap_or(self.entries.len())).rev().find(hit)
        } else {
            (current.map_or(0, |i| i + 1)..self.entries.len()).find(hit)
        };
        if let Some(i) = next {
            self.locate(i);
        } else if older && self.older.is_some() {
            search.seeking = true;
            self.earlier();
        } else {
            let wrap = if older {
                (0..self.entries.len()).rev().find(hit)
            } else {
                (0..self.entries.len()).find(hit)
            };
            if let Some(i) = wrap {
                self.locate(i);
            }
        }
    }

    pub(super) fn search_page(&mut self, matches: Vec<TrajectoryKey>) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        let nearest = matches.last().copied();
        search.hits.extend(matches);
        if !search.seeking {
            return;
        }
        if let Some(i) = nearest.and_then(|key| self.entries.iter().rposition(|e| e.row.key == key))
        {
            search.seeking = false;
            self.locate(i);
        } else if self.older.is_some() {
            self.earlier();
        } else {
            search.seeking = false;
        }
    }
}

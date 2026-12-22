use super::*;
use std::collections::HashMap;

pub(super) enum Jump {
    Previous,
    Related,
}

impl View {
    /// Join the loaded pages in history order. A fork can cut a turn in
    /// two, and old records can omit a step. Only identities link tools.
    pub(super) fn link(&mut self) {
        let mut turn: Option<usize> = None;
        let mut request: Option<usize> = None;
        let mut previous: Option<usize> = None;
        let mut calls = HashMap::new();
        for index in 0..self.entries.len() {
            let (before, tail) = self.entries.split_at_mut(index);
            let entry = &mut tail[0];
            let row = &mut entry.row;
            entry.children = false;
            turn = turn.filter(|i| before[*i].row.turn == row.turn);
            request = request.filter(|i| before[*i].row.turn == row.turn);
            entry.parent = turn;
            match row.kind {
                RowKind::Turn => {
                    entry.parent = None;
                    turn = Some(index);
                    request = None;
                    calls.clear();
                }
                RowKind::Request => {
                    if row.difference.is_none() {
                        row.difference = previous.and_then(|i| {
                            Some(
                                row.request
                                    .as_ref()?
                                    .difference(before[i].row.request.as_ref()?),
                            )
                        });
                    }
                    previous = Some(index);
                    request = Some(index);
                }
                RowKind::TurnEnd => request = None,
                _ => {
                    if let Some(parent) =
                        request.filter(|i| row.step.is_some() && before[*i].row.step == row.step)
                    {
                        entry.parent = Some(parent);
                    }
                    if let Some(id) = row.call_id.clone() {
                        let key = (row.key.source, row.turn, id);
                        if row.kind == RowKind::Tool {
                            calls.insert(key, index);
                        } else if let Some(call) = calls.get(&key).copied() {
                            if row.kind != RowKind::Result || before[call].row.attach_result(row) {
                                entry.parent = Some(call);
                            }
                            if row.kind == RowKind::Result {
                                calls.remove(&key);
                            }
                        }
                    }
                }
            }
            if let Some(parent) = entry.parent {
                before[parent].children = true;
            }
        }
    }

    pub(super) fn depth(&self, mut raw: usize) -> usize {
        let mut depth = 0;
        while let Some(parent) = self.entries[raw].parent {
            depth += 1;
            raw = parent;
        }
        depth
    }

    fn hidden(&self, mut raw: usize) -> bool {
        while let Some(parent) = self.entries[raw].parent {
            if self.folded.contains(&self.entries[parent].row.key) {
                return true;
            }
            raw = parent;
        }
        false
    }

    pub(super) fn reindex(&mut self, key: Option<TrajectoryKey>) {
        self.visible.clear();
        for (i, entry) in self.entries.iter().enumerate() {
            if self.tab.includes(&entry.row) && (self.tab != Tab::Trajectory || !self.hidden(i)) {
                self.visible.push(i);
            }
        }
        if self.follow {
            self.selected = self.visible.len().saturating_sub(1);
        } else if let Some(key) = key {
            if let Some(index) = self
                .visible
                .iter()
                .position(|i| self.entries[*i].row.key == key)
            {
                self.top = index.saturating_sub(self.selected.saturating_sub(self.top));
                self.selected = index;
            }
        }
        self.reveal();
    }

    pub(super) fn set_tab(&mut self, tab: Tab) {
        self.detail = None;
        if self.tab == tab {
            return;
        }
        let raw = self.visible.get(self.selected).copied();
        self.tab = tab;
        self.reindex(None);
        if !self.follow {
            if let Some(raw) = raw {
                self.selected = self
                    .visible
                    .partition_point(|&i| i <= raw)
                    .saturating_sub(1);
                self.reveal();
            }
        }
        self.load_more_for_tab();
    }

    /// Context and Compaction only list matching rows; when the pages read so
    /// far hold none and earlier history remains, read one more page now
    /// instead of waiting for a scroll that an empty list cannot make.
    pub(super) fn load_more_for_tab(&mut self) {
        if self.tab != Tab::Trajectory && self.visible.is_empty() && self.older.is_some() {
            self.earlier();
        }
    }

    pub(super) fn select(&mut self, index: usize) {
        self.detail = None;
        self.follow = false;
        self.selected = index;
        self.reveal();
        if let Some(&raw) = self.visible.get(self.selected) {
            self.timeline.extend(&self.entries, raw);
        }
        if self.top == 0 {
            self.earlier();
        }
    }

    pub(super) fn locate(&mut self, mut raw: usize) {
        self.tab = Tab::Trajectory;
        self.detail = None;
        self.follow = false;
        let key = self.entries[raw].row.key;
        while let Some(parent) = self.entries[raw].parent {
            self.folded.remove(&self.entries[parent].row.key);
            raw = parent;
        }
        self.reindex(Some(key));
    }

    pub(super) fn fold(&mut self, close: bool) {
        if self.tab != Tab::Trajectory {
            return;
        }
        let Some(&raw) = self.visible.get(self.selected) else {
            return;
        };
        let entry = &self.entries[raw];
        let key = entry.row.key;
        let mut selected = key;
        if close {
            if !entry.children || !self.folded.insert(key) {
                if let Some(parent) = entry.parent {
                    selected = self.entries[parent].row.key;
                }
            }
        } else if !self.folded.remove(&key) {
            if let Some(child) = self.entries.get(raw + 1).filter(|e| e.parent == Some(raw)) {
                selected = child.row.key;
            }
        }
        self.detail = None;
        self.follow = false;
        self.reindex(Some(selected));
    }

    pub(super) fn resume_jump(&mut self) {
        if let Some(jump) = self.jump.take() {
            self.notice = None;
            match jump {
                Jump::Previous => self.adjacent_request(false),
                Jump::Related => self.related(),
            }
        }
    }

    fn earlier_for(&mut self, jump: Jump) {
        self.follow = false;
        self.jump = Some(jump);
        self.notice = Some("Reading earlier history…".into());
        self.earlier();
    }

    pub(super) fn adjacent_request(&mut self, after: bool) {
        let Some(&i) = self.visible.get(self.selected) else {
            return;
        };
        let request = if after {
            (i + 1..self.entries.len()).find(|&n| self.entries[n].row.request.is_some())
        } else {
            (0..i)
                .rev()
                .find(|&n| self.entries[n].row.request.is_some())
        };
        if let Some(index) = request {
            self.locate(index);
            self.set_tab(Tab::Context);
        } else if !after && self.older.is_some() {
            self.earlier_for(Jump::Previous);
        } else {
            self.notice = Some("No adjacent request recorded".to_string());
        }
    }

    pub(super) fn related(&mut self) {
        let Some(&raw) = self.visible.get(self.selected) else {
            return;
        };
        let current = &self.entries[raw].row;
        let call = current
            .request
            .as_deref()
            .and_then(|r| r.changes.as_ref())
            .and_then(|c| c.calls.iter().max_by_key(|c| c.after.abs_diff(c.before)));
        let can_find = call.is_some()
            || current.terminal_origin.is_some()
            || (current.kind != RowKind::Tool && current.call_id.is_some());
        let related = (0..raw).rev().find(|&i| {
            let other = &self.entries[i].row;
            if let Some(call) = call {
                let kind = if call.output {
                    RowKind::Result
                } else {
                    RowKind::Tool
                };
                other.kind == kind && other.call_id.as_ref() == Some(&call.call_id)
            } else if let Some(origin) = &current.terminal_origin {
                other.key.source == current.key.source
                    && other.kind == RowKind::Tool
                    && other.call_id.as_ref() == Some(origin)
                    && other.terminal_id == current.terminal_id
            } else {
                current.kind != RowKind::Tool
                    && other.key.source == current.key.source
                    && other.kind == RowKind::Tool
                    && other.turn == current.turn
                    && other
                        .step
                        .zip(current.step)
                        .is_none_or(|(other, current)| other == current)
                    && other.call_id.is_some()
                    && other.call_id == current.call_id
            }
        });
        if let Some(index) = related {
            self.locate(index);
        } else if can_find && self.older.is_some() {
            self.earlier_for(Jump::Related);
        } else {
            self.notice = Some("No related call recorded".into());
        }
    }
}

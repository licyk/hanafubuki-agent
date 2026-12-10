//! The original tool entries retain their order. Each transcript view owns the disclosure.
use super::HistoryCell;
use parking_lot::RwLock;
use ratatui::text::Line;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Debug)]
pub(crate) struct TurnTools {
    pub(crate) id: String,
    enabled: Arc<AtomicBool>,
    state: RwLock<Counts>,
}

#[derive(Default, Debug)]
struct Counts {
    calls: usize,
    edits: usize,
    failed: usize,
    final_answer: bool,
    published: bool,
    mounted: bool,
}

impl TurnTools {
    pub(crate) fn new(enabled: Arc<AtomicBool>) -> Arc<Self> {
        Arc::new(Self {
            id: super::next_activity_id("turn-tools:"),
            enabled,
            state: Default::default(),
        })
    }
    pub(crate) fn add(&self, edit: bool) {
        let mut state = self.state.write();
        state.calls += 1;
        state.edits += usize::from(edit);
    }
    pub(crate) fn failed(&self) {
        self.state.write().failed += 1
    }
    pub(crate) fn active(&self) -> bool {
        self.enabled.load(Ordering::Relaxed) && {
            let s = self.state.read();
            s.final_answer && s.mounted && s.calls != 0
        }
    }
    pub(crate) fn mount(&self) {
        self.state.write().mounted = true;
    }
    pub(crate) fn reopen(&self) {
        self.state.write().final_answer = false
    }
    pub(crate) fn finish(self: &Arc<Self>) -> Option<TurnToolsSummary> {
        self.state.write().final_answer = true;
        self.marker()
    }
    pub(crate) fn marker(self: &Arc<Self>) -> Option<TurnToolsSummary> {
        let mut state = self.state.write();
        if state.published {
            return None;
        }
        state.published = true;
        Some(TurnToolsSummary(self.clone()))
    }
}

#[derive(Debug)]
pub(crate) struct TurnToolsSummary(pub(crate) Arc<TurnTools>);

impl HistoryCell for TurnToolsSummary {
    fn display_lines(&self, _width: u16) -> Vec<Line<'static>> {
        if !self.0.active() {
            return Vec::new();
        }
        let state = self.0.state.read();
        let mut label = format!(
            "Tool activity · {} call{}",
            state.calls,
            if state.calls == 1 { "" } else { "s" }
        );
        if state.edits > 0 {
            label.push_str(&format!(" · {} edited", state.edits));
        }
        if state.failed > 0 {
            label.push_str(&format!(" · {} failed", state.failed));
        }
        vec![label.into()]
    }
    fn raw_lines(&self) -> Vec<Line<'static>> {
        Vec::new()
    }
    fn transcript_lines(&self, _width: u16) -> Vec<Line<'static>> {
        Vec::new()
    }
    fn expanded_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.display_lines(width)
    }
    fn activity_disclosure(&self, _width: u16) -> Option<super::ActivityDisclosure> {
        Some(super::ActivityDisclosure::Header)
    }
    fn activity_ids(&self) -> Vec<String> {
        if self.0.active() {
            vec![self.0.id.clone()]
        } else {
            Vec::new()
        }
    }
    fn revision(&self) -> u64 {
        let s = self.0.state.read();
        (s.calls + s.edits + s.failed) as u64 * 2
            + u64::from(s.final_answer && self.0.enabled.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests;

//! The original tool entries retain their order. Each transcript view owns the disclosure.
use super::HistoryCell;
use chrono::{DateTime, Datelike, Local, NaiveDate};
use hanafubuki_agent_session_types::{AgentMessageId, AgentTurnTiming};
use parking_lot::RwLock;
use ratatui::text::Line;
use std::collections::HashSet;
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
    entries: usize,
    messages: HashSet<AgentMessageId>,
    answer: Option<AgentMessageId>,
    timing: AgentTurnTiming,
    revision: u64,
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
    pub(crate) fn entry(self: &Arc<Self>) -> Arc<Self> {
        self.state.write().entries += 1;
        self.clone()
    }
    pub(crate) fn message(self: &Arc<Self>, id: AgentMessageId) -> MessageWork {
        self.state.write().messages.insert(id);
        MessageWork {
            turn: self.clone(),
            id,
        }
    }
    pub(crate) fn answer(&self, id: AgentMessageId) {
        self.state.write().answer = Some(id);
    }
    pub(crate) fn set_timing(&self, timing: AgentTurnTiming) {
        let mut state = self.state.write();
        // An older page or peer can supply only the duration.
        let previous = state.timing;
        state.timing = AgentTurnTiming {
            turn_working_millis: timing.turn_working_millis.or(previous.turn_working_millis),
            turn_completed_at_millis: timing
                .turn_completed_at_millis
                .or(previous.turn_completed_at_millis),
            turn_thought_millis: if timing.turn_completed_at_millis.is_some() {
                timing.turn_thought_millis
            } else {
                timing.turn_thought_millis.or(previous.turn_thought_millis)
            },
        };
        state.revision += 1;
    }
    pub(crate) fn active(&self) -> bool {
        let state = self.state.read();
        self.enabled.load(Ordering::Relaxed)
            && state.final_answer
            && state.mounted
            && state.count() > 0
    }
    pub(crate) fn has_summary(&self) -> bool {
        let state = self.state.read();
        self.enabled.load(Ordering::Relaxed) && state.final_answer && state.count() > 0
    }
    pub(crate) fn mount(&self) {
        self.state.write().mounted = true;
    }
    pub(crate) fn is_answer(&self, id: AgentMessageId) -> bool {
        self.state.read().answer == Some(id)
    }
    pub(crate) fn reopen(&self) -> bool {
        let mut state = self.state.write();
        state.answer = None;
        std::mem::take(&mut state.final_answer)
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

impl Counts {
    fn count(&self) -> usize {
        self.entries + self.messages.len()
            - usize::from(self.answer.is_some_and(|id| self.messages.contains(&id)))
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MessageWork {
    turn: Arc<TurnTools>,
    id: AgentMessageId,
}

impl MessageWork {
    pub(crate) fn parent(&self) -> Option<Arc<TurnTools>> {
        (self.turn.state.read().answer != Some(self.id)).then(|| self.turn.clone())
    }
}

fn duration(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0 => "<1s".into(),
        1..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m {}s", s / 3600, s / 60 % 60, s % 60),
    }
}

fn completion_label(timing: AgentTurnTiming, count: usize, today: NaiveDate) -> String {
    let mut parts = Vec::new();
    if let Some(worked) = timing.turn_working_millis {
        parts.push(format!("Worked for {}", duration(worked)));
    }
    if let Some(thought) = timing.turn_thought_millis.filter(|ms| *ms > 0) {
        parts.push(format!("Thought for {}", duration(thought)));
    }
    if let Some(time) = timing
        .turn_completed_at_millis
        .and_then(|ms| i64::try_from(ms).ok())
        .and_then(DateTime::from_timestamp_millis)
    {
        let time = time.with_timezone(&Local);
        let format = if time.date_naive() == today {
            "%H:%M"
        } else if time.year() == today.year() {
            "%b %-d at %H:%M"
        } else {
            "%b %-d, %Y at %H:%M"
        };
        parts.push(time.format(format).to_string());
    }
    if parts.is_empty() {
        format!(
            "{count} previous message{}",
            if count == 1 { "" } else { "s" }
        )
    } else {
        parts.join(" • ")
    }
}

pub(super) fn disclosure_line(
    label: Line<'static>,
    width: u16,
    expanded: bool,
    indent: u16,
) -> Line<'static> {
    use ratatui::style::Stylize;
    let indent = usize::from(indent.min(width / 4));
    let arrow = if expanded { "▾" } else { "▸" };
    let mut line = Line::from(format!("{}{arrow} ", " ".repeat(indent))).dim();
    line.extend(label.spans);
    crate::line_truncation::truncate_line_with_ellipsis_if_overflow(line, width.into())
}

#[derive(Debug)]
pub(crate) struct TurnToolsSummary(pub(crate) Arc<TurnTools>);

impl TurnToolsSummary {
    fn lines(&self, width: u16, expanded: bool) -> Vec<Line<'static>> {
        if !self.0.active() {
            return Vec::new();
        }
        let state = self.0.state.read();
        let label = completion_label(state.timing, state.count(), Local::now().date_naive());
        vec![disclosure_line(label.into(), width, expanded, 2)]
    }
}

impl HistoryCell for TurnToolsSummary {
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.lines(width, false)
    }
    fn raw_lines(&self) -> Vec<Line<'static>> {
        Vec::new()
    }
    fn transcript_lines(&self, _width: u16) -> Vec<Line<'static>> {
        Vec::new()
    }
    fn expanded_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.lines(width, true)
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
        (s.count() as u64 + s.revision) * 2
            + u64::from(s.final_answer && self.0.enabled.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests;

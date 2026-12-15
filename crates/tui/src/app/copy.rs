//! Copy feedback takes one existing row, never a transcript cell or a new
//! panel. Switching away discards it, including when the old pane is parked.

use std::time::{Duration, Instant};

use hanafubuki_agent_session_types::AgentSessionId;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Stylize,
    text::Line,
    widgets::{Clear, Widget},
};

use super::{App, Overlay};

#[derive(Clone, Copy, PartialEq)]
enum Surface {
    Conversation,
    Transcript,
    Trajectory,
    Document,
    Settings,
}

pub(super) struct CopyNotice {
    session: Option<AgentSessionId>,
    surface: Surface,
    message: String,
    pub(super) until: Instant,
}

impl CopyNotice {
    pub(super) fn in_document(&self) -> bool {
        self.surface == Surface::Document
    }

    pub(super) fn paint(&self, area: Rect, buf: &mut Buffer) {
        if !area.is_empty() {
            let row = Rect { height: 1, ..area };
            Clear.render(row, buf);
            Line::from(self.message.as_str()).dim().render(row, buf);
        }
    }
}

impl App {
    fn copy_surface(&self) -> Surface {
        match self.overlay {
            Some(Overlay::Transcript(_)) => Surface::Transcript,
            Some(Overlay::Trajectory(_)) => Surface::Trajectory,
            _ if self.workspace.settings_open() => Surface::Settings,
            _ if self.workspace.sidebar.owns_input() => Surface::Document,
            _ => Surface::Conversation,
        }
    }

    pub(super) fn collect_copy_feedback(&mut self) {
        if let Some(message) = self.clipboard.pending.take() {
            let now = Instant::now();
            self.copy_notice = Some(CopyNotice {
                session: self.bridge.session_id(),
                surface: self.copy_surface(),
                message,
                until: now + Duration::from_secs(3),
            });
            self.schedule_frame(now);
        }
    }

    pub(super) fn expire_copy_feedback(&mut self, now: Instant) {
        if self.copy_notice.as_ref().is_some_and(|n| {
            now >= n.until
                || n.session != self.bridge.session_id()
                || n.surface != self.copy_surface()
        }) {
            self.copy_notice = None;
        }
    }
}

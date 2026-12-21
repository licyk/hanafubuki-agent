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
    failed: bool,
    pub(super) until: Instant,
}

impl CopyNotice {
    pub(super) fn in_document(&self) -> bool {
        self.surface == Surface::Document
    }

    pub(super) fn paint(&self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let row = Rect { height: 1, ..area };
        Clear.render(row, buf);
        let line = Line::from(self.message.as_str());
        let line = if self.failed {
            line.red()
        } else {
            line.fg(crate::style::accent_color())
        };
        // The right end of the row, as Codex writes it; a message wider
        // than the row keeps its left part.
        let width = line.width().min(usize::from(area.width)) as u16;
        let target = Rect::new(
            area.right().saturating_sub(width + 1).max(area.x),
            area.y,
            width,
            1,
        );
        line.render(target, buf);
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
        if let Some(feedback) = self.clipboard.pending.take() {
            let now = Instant::now();
            self.copy_notice = Some(CopyNotice {
                session: self.bridge.session_id(),
                surface: self.copy_surface(),
                message: feedback.message,
                failed: feedback.failed,
                until: now + Duration::from_secs(5),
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

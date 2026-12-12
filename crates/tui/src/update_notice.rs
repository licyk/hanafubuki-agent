// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The session header's notice that a newer release exists (Codex's update
//! banner). The command line finds the release,
//! words the action for its installation and hands both over as text,
//! from its cache at launch ([`crate::TuiOptions::update_notice`]) or from
//! its check when that ends ([`TuiUpdateNotifier`]). Local maintenance
//! refreshes it or clears it once the installation is current.

use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};

use crate::app_event::{AppEvent, AppEventSender};
use crate::appearance::AppearanceEvent;
use crate::style::accent_color;

pub use hanafubuki_agent_app_server_protocol::maintenance::UpdateNotice as TuiUpdateNotice;

/// Tells the running interface of a newer release; sent before the
/// interface's loop runs, it is shown at its first frame.
#[derive(Clone, Debug)]
pub struct TuiUpdateNotifier {
    sender: AppEventSender,
}

impl TuiUpdateNotifier {
    pub(crate) fn new(sender: AppEventSender) -> Self {
        Self { sender }
    }

    pub fn notify(&self, notice: TuiUpdateNotice) {
        self.sender
            .send(AppEvent::Appearance(AppearanceEvent::UpdateNotice(Some(
                notice,
            ))));
    }
}

/// The header wraps this line to its available width.
pub(crate) fn notice_line(notice: &TuiUpdateNotice) -> Line<'static> {
    Line::from(vec![
        "Update available: ".dim(),
        Span::styled(notice.version.clone(), Style::default().fg(accent_color())),
        format!(" · {}", notice.action).dim(),
    ])
}

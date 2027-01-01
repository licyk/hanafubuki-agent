// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The chat's status line and terminal title (Codex's
//! `chatwidget/status_surfaces.rs`): they show the session's status as the
//! bridge reads it, with the lists `/statusline` and `/title` set.

use std::time::Instant;

use hanafubuki_agent_settings_types::AgentTuiPreferences;

use super::ChatWidget;
use crate::agent_bridge::SessionStatus;
use crate::appearance::AppearanceEvent;
use crate::status_indicator_widget::waiting_line;

impl ChatWidget {
    pub(crate) fn set_navigation_footer(&mut self, lines: Option<crate::footer_hint::KeyFooter>) {
        self.bottom_pane.set_navigation_footer(lines);
    }

    /// A change of the theme, the status line or the title.
    pub(crate) fn apply_appearance(&mut self, event: AppearanceEvent) {
        if let (AppearanceEvent::UpdateNotice(notice), Some(header)) =
            (&event, &self.session_header)
        {
            header.set_update_notice(notice.clone());
        }
        self.appearance.apply(event);
        self.sync_status_line();
    }

    /// The theme, the status line and the title `preferences` hold.
    pub(crate) fn adopt_appearance(&mut self, preferences: &AgentTuiPreferences) {
        self.appearance.adopt(preferences);
        self.sync_status_line();
    }

    pub(super) fn set_session_status(&mut self, status: SessionStatus) {
        let waiting = status.background.as_ref().and_then(waiting_line);
        self.bottom_pane.set_waiting(waiting);
        self.set_background_hold(background_holds_tab_queue(&status));
        self.update_token_speed(
            status
                .usage
                .as_ref()
                .map(|usage| (usage.output_tokens, usage.last_output_tokens)),
        );
        self.appearance.values_mut().status = Some(status);
        self.sync_status_line();
    }

    fn set_background_hold(&mut self, hold: bool) {
        if self.background_hold == hold {
            return;
        }
        self.background_hold = hold;
        self.bottom_pane.composer.set_background_tab_queues(hold);
        if !hold && !self.is_task_running() && self.input_queue.has_queued() {
            self.input_queue.background_settled();
            self.advance_input_queue();
        }
        self.request_redraw();
    }

    /// The status line as the settings and the session have it now.
    pub(super) fn sync_status_line(&mut self) {
        self.appearance.values_mut().plan_mode =
            self.mode == hanafubuki_agent_session_types::AgentSessionMode::Plan;
        self.bottom_pane.set_goal(
            self.appearance
                .values_mut()
                .status
                .as_ref()
                .and_then(|status| status.goal.as_ref()),
        );
        let overflow = self.appearance.overflow();
        self.bottom_pane
            .set_status_rows(self.appearance.status_rows(), overflow);
    }

    /// The terminal's title at `now`, and whether it changes with time.
    pub(crate) fn terminal_title(&mut self, now: Instant) -> (String, bool) {
        self.appearance.values_mut().task_running = self.bottom_pane.is_task_running();
        (
            self.appearance.terminal_title(now),
            self.appearance.title_is_animated(),
        )
    }
}

/// Whether Tab input should wait for background work: terminals and
/// sub-agents still running, or background events queued for a wake turn
/// that wakes are on for. When wakes are paused or off, queued events wait
/// for the person's next message anyway, so only the running work holds.
fn background_holds_tab_queue(status: &crate::agent_bridge::SessionStatus) -> bool {
    let Some(background) = &status.tree_background else {
        return false;
    };
    if !background.work.is_empty() {
        return true;
    }
    use hanafubuki_agent_client_types::AgentWakeState;
    background.wake == AgentWakeState::On && background.pending_wake_events > 0
}

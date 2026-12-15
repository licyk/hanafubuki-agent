//! The chat of the second conversation (the side conversation, a subagent
//! shown): this chat's settings over a sender of its own, which runs only
//! the commands that make sense there.

use super::{ChatWidget, ChatWidgetInit};
use crate::app_event::AppEventSender;
use crate::commands::SECOND_CONVERSATION_COMMANDS;
use crate::tui::FrameRequester;

impl ChatWidget {
    pub(crate) fn confirm_side_close(
        &mut self,
        id: hanafubuki_agent_session_types::AgentSessionId,
        losses: String,
    ) {
        use crate::app::WorkspaceEvent;
        use crate::app_event::AppEvent;
        use crate::bottom_pane::{SelectionItem, SelectionViewParams};
        self.bottom_pane.show_command_selection_view(
            "close",
            SelectionViewParams {
                title: Some("Close this side conversation?".into()),
                subtitle: Some(format!("This will {losses}.")),
                items: vec![
                    SelectionItem {
                        name: "Cancel".into(),
                        dismiss_on_select: true,
                        ..Default::default()
                    },
                    SelectionItem {
                        name: "Close".into(),
                        dismiss_on_select: true,
                        actions: vec![Box::new(move |tx| {
                            tx.send(AppEvent::Workspace(WorkspaceEvent::ConfirmedSideClose(id)))
                        })],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        );
        self.request_redraw();
    }

    pub(crate) fn return_side_message(
        &mut self,
        message: Option<crate::user_message::UserMessage>,
    ) {
        if let Some(mut message) = message {
            message.prepend("/side ");
            message.kind = crate::user_message::InputKind::Command;
            self.bottom_pane.restore_draft(message);
        }
    }

    pub(crate) fn abandon_side_request(&mut self) {
        if let Some((_, message)) = self.opening_side.take() {
            self.return_side_message(message);
        }
    }

    pub(crate) fn side_unavailable(&self) -> Option<&'static str> {
        if self.opening_side.is_some() {
            Some("A side conversation is already opening.")
        } else {
            self.bottom_pane.composer.access.notice()
        }
    }

    pub(crate) fn has_unsent_input(&self) -> bool {
        !self.composer_is_empty()
            || self.bottom_pane.is_in_paste_burst()
            || self.opening_side.as_ref().is_some_and(|(_, m)| m.is_some())
            || self.has_pending_input()
    }

    /// Paint the retained composer and live work, returning the transcript's rows.
    pub(crate) fn paint_parked(
        &self,
        area: ratatui::layout::Rect,
        buf: &mut ratatui::buffer::Buffer,
    ) -> ratatui::layout::Rect {
        use crate::render::renderable::Renderable;
        use ratatui::layout::Rect;

        let mut transcript = self.bottom_pane.composer.paint_parked(area, buf);
        if let Some(status) = self.bottom_pane.status_widget() {
            let height = status.desired_height(area.width).min(transcript.height);
            transcript.height -= height;
            status.render(
                Rect {
                    y: transcript.bottom(),
                    height,
                    ..area
                },
                buf,
            );
        }
        transcript
    }

    pub(crate) fn allow_side_commands(&mut self, saved: bool) {
        self.bottom_pane
            .set_command_scope(Some(&crate::commands::side_commands(saved)));
    }

    /// A chat like this one, sending through `app_event_tx`.
    pub(crate) fn second(&self, app_event_tx: AppEventSender) -> ChatWidget {
        let mut chat = ChatWidget::new(ChatWidgetInit {
            frame_requester: FrameRequester::new(app_event_tx.clone()),
            app_event_tx,
            enhanced_keys_supported: self.bottom_pane.enhanced_keys_supported(),
            directory: self.directory.clone(),
            owned_transcript: self.owned_transcript,
            fullscreen_preference: self.preferences.fullscreen_transcript,
            model_override: self.model_override,
            appearance: self.appearance.clone(),
        });
        chat.set_preferences(self.preferences.clone());
        chat.set_vim_enabled(self.vim_enabled());
        // The first chat looked for the hooks to review already.
        chat.hooks_checked = true;
        chat.bottom_pane
            .set_command_scope(Some(SECOND_CONVERSATION_COMMANDS));
        chat
    }
}

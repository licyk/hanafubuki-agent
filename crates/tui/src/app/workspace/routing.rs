// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Route events to the focused, side, or parked parent conversation.

use std::io::{self, Write};

use ratatui::backend::Backend;

use super::{Focus, Parked, WorkspaceEvent};
use crate::agent_bridge::AgentReply;
use crate::app::App;
use crate::app_event::AppEvent;
use crate::tui::Tui;

/// Where an event goes.
pub(in crate::app) enum Route {
    /// To the conversation the app's fields hold, or the app itself.
    Here(AppEvent),
    Parked(AppEvent),
    Hidden(usize, AppEvent),
    Parent(AppEvent),
    Workspace(WorkspaceEvent),
    /// A closed conversation's.
    Dropped,
}

impl App {
    /// The connection multiplexes all side chats through one event subscription.
    pub(in crate::app) fn peer_event(&self, event: AppEvent) -> AppEvent {
        let session = match &event {
            AppEvent::Agent(event) => event.session_id,
            AppEvent::AgentReply(
                crate::agent_bridge::AgentReply::Input(
                    crate::agent_bridge::InputReply::InputProgress(id, _),
                )
                | crate::agent_bridge::AgentReply::ReloadSession(id)
                | crate::agent_bridge::AgentReply::PeerApproval { session_id: id, .. }
                | crate::agent_bridge::AgentReply::PeerQuestion { session_id: id, .. },
            ) => *id,
            _ => return event,
        };
        let tab = self
            .workspace
            .second
            .iter()
            .chain(&self.workspace.hidden)
            .find(|tab| tab.kind.is_chat() && tab.session == session);
        match tab {
            Some(tab) => AppEvent::Second(tab.id, Box::new(event)),
            None => event,
        }
    }
    /// Where `event` goes: a conversation's own events to that
    /// conversation, the rest to the app.
    pub(in crate::app) fn route_event(&mut self, event: AppEvent) -> Route {
        let (event, owner) = match event {
            AppEvent::Second(id, inner) => {
                if let AppEvent::InsertHistoryCell(cell) = inner.as_ref() {
                    if cell.as_any().is::<crate::history_cell::UserHistoryCell>() {
                        self.invalidate_side_prompt(id);
                    }
                }
                if let AppEvent::Agent(event) = inner.as_ref() {
                    if let hanafubuki_agent_session_types::AgentEventKind::SessionTitleUpdated {
                        title,
                    } = &event.kind
                    {
                        if let Some(tab) = self
                            .workspace
                            .second
                            .iter_mut()
                            .chain(&mut self.workspace.hidden)
                            .find(|tab| tab.id == id)
                        {
                            tab.title.clone_from(&title.value);
                            self.workspace.sidebar.chooser_dirty = true;
                        }
                    }
                }
                if self.workspace.second.as_ref().map(|second| second.id) == Some(id) {
                    (*inner, Some(Focus::Second))
                } else if self.workspace.child.as_ref().map(|child| child.id) == Some(id) {
                    (*inner, Some(Focus::Main))
                } else if let Some(index) =
                    self.workspace.hidden.iter().position(|tab| tab.id == id)
                {
                    return match *inner {
                        AppEvent::Workspace(event) => Route::Workspace(event),
                        AppEvent::ExternalEditor | AppEvent::Exit => Route::Dropped,
                        event => Route::Hidden(index, event),
                    };
                } else {
                    return Route::Dropped;
                }
            }
            event => (event, self.workspace.child.is_none().then_some(Focus::Main)),
        };
        let focus = self.workspace.second.as_ref().map(|second| second.focus);
        match event {
            AppEvent::Workspace(event) => Route::Workspace(event),
            AppEvent::Exit if owner == Some(Focus::Second) => {
                Route::Workspace(WorkspaceEvent::CloseSide)
            }
            AppEvent::Exit if owner == Some(Focus::Main) && self.workspace.child.is_some() => {
                Route::Workspace(WorkspaceEvent::OpenChild(self.main_session_id().unwrap()))
            }
            // All conversations hear of the Agent's state and keep streaming.
            AppEvent::AgentBackground(
                hanafubuki_agent_client_types::AgentBackgroundEvent::Changed { root },
            ) => {
                for tab in &mut self.workspace.hidden {
                    tab.parked.bridge.tree_changed(root);
                }
                if self.workspace.second.is_some() {
                    self.on_parked(|app| app.bridge.tree_changed(root));
                }
                if self.workspace.child.is_some() {
                    self.swap_parent();
                    self.bridge.tree_changed(root);
                    self.swap_parent();
                }
                Route::Here(event)
            }
            AppEvent::AgentStatusChanged
            | AppEvent::CommitTick
            | AppEvent::AgentReply(AgentReply::ConnectionLost) => {
                for tab in &mut self.workspace.hidden {
                    conversation_tick(&mut tab.parked.bridge, &mut tab.parked.chat_widget, &event);
                }
                if self.workspace.second.is_some() {
                    self.on_parked(|app| app.conversation_tick(&event));
                }
                if self.workspace.child.is_some() {
                    self.swap_parent();
                    self.conversation_tick(&event);
                    self.swap_parent();
                }
                Route::Here(event)
            }
            AppEvent::Agent(_)
            | AppEvent::AgentReply(_)
            | AppEvent::AgentBackground(_)
            | AppEvent::Op(_)
            | AppEvent::SelectionAction(_)
            | AppEvent::QueuedAction(..)
            | AppEvent::CommandSettled(_)
            | AppEvent::UiCommand(..)
            | AppEvent::ExtensionContinue(..)
            | AppEvent::ExtensionResult(..)
            | AppEvent::ReportReply(..)
            | AppEvent::CommandReport(..)
            | AppEvent::TurnNote(_)
            | AppEvent::InsertHistoryCell(_)
            | AppEvent::InsertLiveEntry(_)
            | AppEvent::LiveEntryCompleted(_)
            | AppEvent::StreamUpdate(_)
            | AppEvent::ConsolidateStream(_)
            | AppEvent::CommandStep(_)
            | AppEvent::Command(_)
            | AppEvent::StartFileSearch(_)
            | AppEvent::FileSearchResult { .. }
            | AppEvent::PreviewAttachment(..)
            | AppEvent::AttachmentPreview(..)
            | AppEvent::ReadPaste(_)
            | AppEvent::PasteReady(..)
            | AppEvent::ReadRecentMessages
            | AppEvent::RecentMessagesRead(_)
                if owner.is_none() || focus.is_some_and(|focus| Some(focus) != owner) =>
            {
                if owner.is_none() {
                    Route::Parent(event)
                } else {
                    Route::Parked(event)
                }
            }
            // Only the focused conversation can take over the terminal.
            AppEvent::ExternalEditor
                if owner.is_none() || focus.is_some_and(|focus| Some(focus) != owner) =>
            {
                Route::Dropped
            }
            event => Route::Here(event),
        }
    }

    /// Handles the parked conversation's `event` with its fields swapped
    /// in; `false` when the app should exit.
    pub(in crate::app) fn handle_parked<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        event: AppEvent,
    ) -> bool {
        let Some(second) = self.workspace.second.as_ref() else {
            return true;
        };
        let parked = second.focus.other();
        self.swap_conversations();
        self.workspace.handling = Some(parked);
        let keep_running = self.handle_here(tui, event);
        self.workspace.handling = None;
        self.swap_conversations();
        keep_running
    }

    pub(in crate::app) fn handle_hidden<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        index: usize,
        event: AppEvent,
    ) -> bool {
        let mut tab = self.workspace.hidden.remove(index);
        self.swap_parked(&mut tab.parked);
        self.workspace.handling = Some(Focus::Second);
        let keep_running = self.handle_here(tui, event);
        self.workspace.handling = None;
        self.swap_parked(&mut tab.parked);
        self.workspace.hidden.insert(index, tab);
        keep_running
    }

    fn on_parked(&mut self, call: impl FnOnce(&mut Self)) {
        self.swap_conversations();
        call(self);
        self.swap_conversations();
    }

    fn conversation_tick(&mut self, event: &AppEvent) {
        conversation_tick(&mut self.bridge, &mut self.chat_widget, event)
    }

    pub(in crate::app) fn handle_parent<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        event: AppEvent,
    ) -> bool {
        self.swap_parent();
        self.workspace.handling = Some(Focus::Main);
        let keep_running = self.handle_here(tui, event);
        self.workspace.handling = None;
        self.swap_parent();
        keep_running
    }

    fn swap_parent(&mut self) {
        let Some(mut child) = self.workspace.child.take() else {
            return;
        };
        self.swap_parked(&mut child.parked);
        self.workspace.child = Some(child);
    }

    pub(super) fn swap_conversations(&mut self) {
        let Some(mut second) = self.workspace.second.take() else {
            return;
        };
        self.swap_parked(&mut second.parked);
        second.focus = second.focus.other();
        self.workspace.second = Some(second);
    }

    pub(super) fn swap_parked(&mut self, parked: &mut Parked) {
        std::mem::swap(&mut self.chat_widget, &mut parked.chat_widget);
        std::mem::swap(&mut self.bridge, &mut parked.bridge);
        std::mem::swap(&mut self.app_event_tx, &mut parked.app_event_tx);
        std::mem::swap(&mut self.transcript_cells, &mut parked.transcript_cells);
        self.stream_tails.invalidate();
        std::mem::swap(&mut self.transcript_view, &mut parked.transcript_view);
        std::mem::swap(&mut self.tail, &mut parked.tail);
        std::mem::swap(&mut self.older_transcript, &mut parked.older_transcript);
        parked.chat_widget.set_input_focus(false);
        self.chat_widget.set_input_focus(true);
    }
}

fn conversation_tick(
    bridge: &mut crate::agent_bridge::AgentBridge,
    chat: &mut crate::chatwidget::ChatWidget,
    event: &AppEvent,
) {
    let update = match event {
        AppEvent::CommitTick => return chat.on_commit_tick(),
        AppEvent::AgentReply(AgentReply::ConnectionLost) => {
            bridge.reply(AgentReply::ConnectionLost)
        }
        _ => bridge.status_changed(),
    };
    if let Some(update) = update {
        chat.handle_turn_update(update);
    }
}

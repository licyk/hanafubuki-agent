// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

//! Sidebar chat and agent tabs keep their own bridge, input and transcript.

use std::io::{self, Write};

use hanafubuki_agent_session_types::AgentSessionId;
use ratatui::backend::Backend;

use super::{sidebar::Opening, App, Focus, Second};
use crate::agent_bridge::{AgentReply, SidebarSession};
use crate::sidebar_files::ListingNotice;
use crate::tui::Tui;
use crate::user_message::UserMessage;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TabKind {
    Temporary,
    Saved,
    Agent,
}

impl TabKind {
    pub(super) fn is_chat(self) -> bool {
        self != Self::Agent
    }
}

impl App {
    fn side_tabs(&self) -> impl Iterator<Item = &Second> {
        self.workspace.second.iter().chain(&self.workspace.hidden)
    }

    pub(in crate::app) fn sidebar_chats(&self) -> Vec<(AgentSessionId, String)> {
        let mut tabs = self
            .side_tabs()
            .filter(|tab| tab.kind.is_chat())
            .map(|tab| (tab.session, tab.title.clone()))
            .collect::<Vec<_>>();
        tabs.sort_by_key(|(id, _)| *id);
        tabs
    }

    pub(in crate::app) fn active_sidebar_agent(&self) -> Option<AgentSessionId> {
        self.workspace
            .second
            .as_ref()
            .filter(|tab| !tab.kind.is_chat())
            .map(|tab| tab.session)
    }

    pub(in crate::app) fn active_sidebar_chat(&self) -> Option<AgentSessionId> {
        self.workspace
            .second
            .as_ref()
            .filter(|tab| tab.kind.is_chat())
            .map(|tab| tab.session)
    }

    pub(in crate::app) fn update_sidebar_agents(
        &mut self,
        update: &crate::agent_bridge::TurnUpdate,
    ) {
        if let crate::agent_bridge::TurnUpdate::Subagents(
            crate::agent_bridge::SubagentsReply::Changed(agents),
        ) = update
        {
            if self.bridge.session_id() == self.workspace.shown {
                self.workspace.sidebar_agents = agents.iter().skip(1).cloned().collect();
                self.workspace.sidebar.chooser_dirty = true;
            }
        }
    }

    pub(in crate::app) fn request_sidebar_sessions(&mut self) {
        if let Some(parent) = self.main_session_id() {
            if self.workspace.sidebar.choosing() {
                let first = self.workspace.saved_chats.is_empty()
                    && self.workspace.sidebar_agents.is_empty()
                    && self.workspace.hidden.is_empty();
                self.workspace.sidebar.notice = Some(ListingNotice::Loading(if first {
                    "Loading conversations…"
                } else {
                    "Refreshing conversations…"
                }));
            }
            self.main_bridge().list_sidebar_sessions(parent);
        }
    }

    pub(super) fn sidebar_sessions_read(
        &mut self,
        parent: AgentSessionId,
        saved: Result<Vec<(AgentSessionId, String)>, String>,
        agents: Result<Vec<crate::agent_bridge::NavigationAgent>, String>,
    ) {
        if self.main_session_id() != Some(parent) {
            return;
        }
        let ws = &mut self.workspace;
        if matches!(ws.sidebar.notice, Some(ListingNotice::Loading(_))) {
            ws.sidebar.notice = None;
        }
        match saved {
            Ok(saved) => ws.saved_chats = saved,
            Err(error) => ws.sidebar.notice = Some(ListingNotice::Failed(error)),
        }
        match agents {
            Ok(agents) => ws.sidebar_agents = agents,
            Err(error) => ws.sidebar.notice = Some(ListingNotice::Failed(error)),
        }
    }

    pub(in crate::app) fn hide_side_chat<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) {
        self.workspace.sidebar.set_opening(None);
        self.set_focus(tui, Focus::Main);
        if let Some(second) = self.workspace.second.take() {
            // Agent journals can be reopened; only a conversation owns a draft and live sink.
            if second.kind.is_chat() {
                self.workspace.hidden.push(second);
            }
            self.workspace.side_divider.bind(None);
            self.workspace.layout = None;
        }
    }

    pub(in crate::app) fn new_side_chat<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        saved: bool,
    ) {
        if let Err(error) = self.begin_opening_side(saved, None) {
            self.side_open_error(tui, None, error);
        }
    }

    // An in-flight request stays with its composer, even if that tab loses focus.
    fn side_request_owner(
        &mut self,
        request: uuid::Uuid,
    ) -> Option<&mut crate::chatwidget::ChatWidget> {
        std::iter::once(&mut self.chat_widget)
            .chain(
                self.workspace
                    .second
                    .iter_mut()
                    .chain(&mut self.workspace.hidden)
                    .map(|tab| &mut tab.parked.chat_widget),
            )
            .chain(
                self.workspace
                    .child
                    .iter_mut()
                    .map(|child| &mut child.parked.chat_widget),
            )
            .find(|chat| {
                chat.opening_side
                    .as_ref()
                    .is_some_and(|(id, _)| *id == request)
            })
    }

    pub(super) fn begin_opening_side(
        &mut self,
        saved: bool,
        message: Option<UserMessage>,
    ) -> Result<(), String> {
        let request = uuid::Uuid::new_v4();
        let result = if let Some(reason) = self.chat_widget.side_unavailable() {
            Err(reason.to_owned())
        } else {
            self.main_bridge().open_side(request, saved)
        };
        if let Err(error) = result {
            self.chat_widget.return_side_message(message);
            return Err(error);
        }
        self.chat_widget.opening_side = Some((request, message));
        self.workspace
            .sidebar
            .set_opening(Some(Opening::New(request)));
        Ok(())
    }

    pub(super) fn finish_opening_side<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        request: uuid::Uuid,
        opened: Result<Box<crate::agent_bridge::OpenedSide>, String>,
    ) {
        let current = self.workspace.sidebar.opening() == Some(Opening::New(request));
        let parent = self.main_session_id();
        if current {
            self.workspace.sidebar.set_opening(None);
        }
        let owner = self.side_request_owner(request);
        if !current
            || owner.is_none()
            || opened
                .as_ref()
                .is_ok_and(|side| Some(side.parent) != parent)
        {
            // Navigation wins. Return the draft to its composer without stealing focus.
            if let Some(chat) = owner {
                chat.abandon_side_request();
            }
            if let Ok(side) = opened {
                if side.saved {
                    self.request_sidebar_sessions();
                } else if let Some(id) = side.session.target.session_id() {
                    self.main_bridge().close_side(id, false);
                }
            }
            return;
        }
        match opened {
            Ok(side) => {
                let message = owner
                    .and_then(|chat| chat.opening_side.take())
                    .and_then(|(_, message)| message);
                self.side_opened(tui, *side, message);
            }
            Err(error) => {
                if let Some(chat) = owner {
                    chat.abandon_side_request();
                }
                self.side_open_error(tui, None, error);
            }
        }
    }

    pub(in crate::app) fn select_side_chat<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        id: AgentSessionId,
    ) {
        self.workspace.sidebar.set_opening(None);
        if self.active_sidebar_chat() == Some(id) {
            self.set_focus(tui, Focus::Second);
            return;
        }
        if let Some(index) = self
            .workspace
            .hidden
            .iter()
            .position(|tab| tab.session == id)
        {
            let tab = self.workspace.hidden.remove(index);
            self.hide_side_chat(tui);
            self.workspace.second = Some(tab);
            self.set_focus(tui, Focus::Second);
            return;
        }
        let Some(parent) = self.main_session_id() else {
            return;
        };
        self.workspace
            .sidebar
            .set_opening(Some(Opening::Reading(id)));
        self.main_bridge().read_sidebar_session(parent, id, false);
    }

    pub(in crate::app) fn dock_subagent<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        id: AgentSessionId,
    ) {
        if self.active_sidebar_agent() == Some(id) {
            self.workspace.sidebar.set_opening(None);
            self.set_focus(tui, Focus::Second);
            return;
        }
        let Some(parent) = self.main_session_id() else {
            return;
        };
        if !self
            .workspace
            .sidebar_agents
            .iter()
            .any(|agent| agent.session_id == id)
        {
            return;
        }
        self.workspace
            .sidebar
            .set_opening(Some(Opening::Reading(id)));
        self.main_bridge().read_sidebar_session(parent, id, true);
    }

    pub(super) fn sidebar_session_read<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        parent: AgentSessionId,
        id: AgentSessionId,
        read: Result<SidebarSession, String>,
    ) {
        if self.workspace.sidebar.opening() != Some(Opening::Reading(id))
            || self.main_session_id() != Some(parent)
        {
            return;
        }
        self.workspace.sidebar.set_opening(None);
        let read = match read {
            Ok(read) => read,
            Err(error) => return self.side_open_error(tui, Some(id), error),
        };
        self.enter_dock(tui);
        match read {
            SidebarSession::Saved(session, title) => {
                self.install_second(tui, parent, id, TabKind::Saved, title);
                if let Some(update) = self.bridge.reply(AgentReply::SessionOpened(session)) {
                    self.show_update(update);
                }
            }
            SidebarSession::Agent(opened) => {
                self.install_second(tui, parent, id, TabKind::Agent, opened.title.clone());
                self.bridge.watch_only = true;
                for update in self.bridge.show_child(*opened) {
                    self.show_update(update);
                }
            }
        }
    }

    pub(super) fn side_open_error<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        target: Option<AgentSessionId>,
        error: String,
    ) {
        if self.workspace.second.is_none() && self.workspace.sidebar.uses_fullscreen() {
            if !self.workspace.sidebar.choosing() {
                self.open_sidebar(tui);
            }
            self.workspace
                .sidebar
                .set_opening(Some(Opening::Failed(target)));
            self.workspace.sidebar.notice = Some(ListingNotice::Failed(error));
        } else {
            self.chat_widget
                .show_result("side", crate::history_cell::new_error_event(error));
        }
    }

    pub(super) fn request_close_second<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) {
        if let Some(id) = self.active_sidebar_chat() {
            let losses = self.side_close_losses(id, false, true);
            if !losses.is_empty() {
                self.chat_widget
                    .confirm_side_close(id, losses.join(" and "));
                return;
            }
        }
        self.close_second(tui);
    }

    pub(in crate::app) fn side_close_losses(
        &self,
        id: AgentSessionId,
        archive: bool,
        explicit: bool,
    ) -> Vec<&'static str> {
        let mut losses = Vec::new();
        if let Some(tab) = self
            .side_tabs()
            .find(|tab| tab.session == id && tab.kind.is_chat())
        {
            let chat = if tab.focus == Focus::Second {
                &self.chat_widget
            } else {
                &tab.parked.chat_widget
            };
            if chat.is_task_running() {
                losses.push("stop the running turn");
            }
            if chat.has_unsent_input() {
                losses.push("discard unsent input");
            }
            if tab.kind == TabKind::Temporary && (!explicit || !losses.is_empty()) {
                losses.push("lose this temporary chat’s history");
            }
        }
        if archive {
            losses.push("remove this chat from Side chats");
        }
        losses
    }

    pub(in crate::app) fn close_side_tab<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        id: AgentSessionId,
        archive: bool,
    ) {
        if self.active_sidebar_agent() == Some(id) {
            self.leave_second(tui);
            return;
        }
        let kind = self
            .side_tabs()
            .find(|tab| tab.session == id)
            .map(|tab| tab.kind);
        let attached = kind == Some(TabKind::Saved)
            || self
                .workspace
                .saved_chats
                .iter()
                .any(|(saved, _)| *saved == id);
        if kind.is_none() && !attached {
            return;
        }
        if self.workspace.closing_tabs.insert(id) {
            self.main_bridge().close_side(id, archive && attached);
        }
    }

    pub(super) fn side_tab_closed<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        id: AgentSessionId,
        archive: bool,
        result: Result<(), String>,
    ) {
        self.workspace.closing_tabs.remove(&id);
        if let Err(error) = result {
            if self.workspace.sidebar.closing.remove(&id) {
                self.workspace.sidebar.notice = Some(ListingNotice::Failed(error));
            } else {
                self.chat_widget
                    .show_result("close", crate::history_cell::new_error_event(error));
            }
            return;
        }
        let visible_here = self.side_tabs().any(|tab| tab.session == id)
            || self
                .workspace
                .saved_chats
                .iter()
                .any(|(saved, _)| *saved == id);
        if !visible_here {
            return;
        }
        if self.active_sidebar_chat() == Some(id) {
            self.leave_second(tui);
        }
        self.workspace.hidden.retain(|tab| tab.session != id);
        if archive {
            self.workspace.saved_chats.retain(|(saved, _)| *saved != id);
        }
        self.request_sidebar_sessions();
        self.sidebar_tab_closed(tui, id);
    }
}

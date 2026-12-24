// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/config`'s settings center in the app: open over the whole screen (the
//! alternate screen in Scrollback) with the pointer, its keys, clicks and
//! pastes handed to it, its calls run off the loop, and a page that is a
//! command's views drawn from the command's view in the bottom pane, which
//! keeps its replies and its next steps.

use std::io::{self, Write};
use std::time::Instant;

use crate::footer_hint::Footer;
use ratatui::backend::Backend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};

use super::{SettingsPageAction, WorkspaceEvent};
use crate::agent_bridge::CatalogReply;
use crate::app::App;
use crate::app_event::AppEvent;
use crate::settings_center::{CenterRequest, MouseRoute, SettingsCenter};
use crate::tui::Tui;

impl App {
    /// Another connection wrote the server's settings (settings or TUI
    /// preferences): this interface takes the new preferences through the
    /// one entry ([`Self::adopt_tui_preferences`]), reads the Provider
    /// registry and the configuration warnings again, and refreshes the
    /// settings center, if it is open. The interface state is not read here:
    /// only `interface.changed` reads and installs it. A notice at or below
    /// the revision already handled is ignored.
    pub(crate) fn server_settings_changed<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        revision: u64,
    ) {
        if revision != 0 && revision <= self.settings_revision {
            return;
        }
        self.settings_revision = self.settings_revision.max(revision);
        self.reload_server_preferences();
        if let Some(registry) = self.bridge.provider_registry() {
            self.chat_widget.provider_registry_changed(&registry);
        }
        self.chat_widget
            .set_agent_warnings(self.bridge.config_warnings());
        if let Some(center) = self.workspace.settings_mut() {
            center.refresh();
        }
        self.run_settings_requests(tui);
        self.schedule_frame(Instant::now());
    }

    /// Another connection changed the interface state (pinned, hidden and
    /// seen agents, usage): this interface reads it again and installs it
    /// through [`Self::install_interface_state`], as a load at start does. A
    /// notice at or below the revision already handled is ignored.
    pub(crate) fn server_interface_changed(&mut self, revision: u64) {
        if revision != 0 && revision <= self.interface_revision {
            return;
        }
        self.interface_revision = self.interface_revision.max(revision);
        let state = self.bridge.read_interface_state();
        self.install_interface_state(state);
    }

    pub(super) fn open_settings_center<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        target: Option<String>,
        record: Option<String>,
    ) {
        if self.workspace.settings.is_some() {
            return;
        }
        self.enter_alt_screen(tui, true);
        self.workspace.settings = Some(SettingsCenter::new(target, record));
        self.run_settings_requests(tui);
    }

    /// The action a page of the center asked for, run as the center's.
    pub(super) fn run_settings_action<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        action: SettingsPageAction,
    ) {
        if let Some(center) = self.workspace.settings.as_mut() {
            center.run_action(
                &action.collection,
                action.record.as_deref(),
                &action.action,
                action.values,
            );
            self.run_settings_requests(tui);
        }
    }

    /// The center's key, while it is open: `false` when it is not. A page
    /// that is a command's views gets it as the command's view would.
    pub(crate) fn handle_settings_key<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        key: KeyEvent,
    ) -> bool {
        let Some(center) = self.workspace.settings.as_mut() else {
            return false;
        };
        center.cancel_press();
        match center.hosted_command() {
            Some(_) => {
                // Ctrl-C closes the view as Esc does, never the interface.
                let key = if key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('c')
                {
                    KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
                } else {
                    key
                };
                self.chat_widget.handle_key_event(key);
                self.queue_settings_page_check();
            }
            None => center.handle_key(key),
        }
        self.run_settings_requests(tui);
        self.schedule_frame(Instant::now());
        true
    }

    /// The pointer, while the center is open: `false` when it is not.
    pub(crate) fn handle_settings_mouse<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        mouse: MouseEvent,
    ) -> bool {
        let Some(center) = self.workspace.settings.as_mut() else {
            return false;
        };
        match center.handle_mouse(mouse) {
            MouseRoute::Center => self.run_settings_requests(tui),
            MouseRoute::HostedKey(key) => return self.handle_settings_key(tui, key),
            MouseRoute::Hosted => {
                if !self.chat_widget.handle_picker_mouse(mouse) {
                    return true;
                }
                self.queue_settings_page_check();
            }
        }
        self.schedule_frame(Instant::now());
        true
    }

    /// Pasted text, while the center is open: `false` when it is not.
    pub(crate) fn handle_settings_paste(&mut self, text: &str) -> bool {
        let Some(center) = self.workspace.settings.as_mut() else {
            return false;
        };
        center.cancel_press();
        match center.hosted_command() {
            Some(_) => self.chat_widget.handle_paste(text.to_string()),
            None => center.handle_paste(text),
        }
        self.schedule_frame(Instant::now());
        true
    }

    /// Draws the center over the screen, and the command's view that is
    /// its page.
    pub(crate) fn draw_settings_center<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) -> io::Result<bool> {
        let Some(center) = self.workspace.settings.as_mut() else {
            return Ok(false);
        };
        let chat = &self.chat_widget;
        tui.draw(u16::MAX, |frame| {
            let area = frame.area();
            // The view's page within the command's is a breadcrumb, so the
            // view says which it shows before the center paints them.
            if let Some(view) = center
                .hosted_command()
                .and_then(|command| chat.command_view(command))
            {
                center.show_hosted_subpage(view.subpage());
            }
            let hosted = center.render(area, frame.buffer_mut());
            let mut cursor = center.cursor();
            if let (Some(body), Some(command)) = (hosted, center.hosted_command()) {
                if let Some(view) = chat.command_view(command) {
                    let available = body
                        .height
                        .saturating_sub(3)
                        .max(u16::from(body.height > 1));
                    let footer = Footer::fit_keys(view.settings_hints(), body.width, available);
                    let buttons = ratatui::layout::Rect {
                        y: body.bottom() - footer.height(),
                        height: footer.height(),
                        ..body
                    };
                    center.hosted_controls(
                        footer.paint(buttons, frame.buffer_mut()),
                        view.captures_keys(),
                    );
                    let height = view
                        .desired_height(body.width)
                        .min(body.height - buttons.height);
                    let body = ratatui::layout::Rect { height, ..body };
                    view.render(body, frame.buffer_mut());
                    view.hover_targets(&mut frame.hover_targets);
                    cursor = view.cursor_pos(body);
                }
            }
            center.hover_targets(&mut frame.hover_targets);
            if let Some(notice) = &self.copy_notice {
                notice.paint(area, frame.buffer_mut());
            }
            if let Some(position) = cursor {
                frame.set_cursor_position(position);
            }
        })?;
        if let Some(deadline) = center.notice_deadline() {
            self.schedule_frame(deadline);
        }
        Ok(true)
    }

    pub(super) fn settings_reply<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        reply: CatalogReply,
    ) {
        let preferences = reply.preferences.clone();
        if let Some(registry) = &reply.registry {
            self.chat_widget.provider_registry_changed(registry);
        }
        let servers = reply.remote_servers.clone();
        if let Some(center) = self.workspace.settings.as_mut() {
            center.on_reply(reply);
            self.run_settings_requests(tui);
        }
        if let Some(servers) = servers {
            self.install_remote_servers(servers);
        }
        if let Some(preferences) = preferences {
            let _ = self.adopt_tui_preferences(preferences);
        }
    }

    /// The named servers a save left: the interface's own connection profile
    /// takes them, so `/remote <name>` reaches the server now and its
    /// completion offers it. A peer's save is not this interface's: the
    /// profile that resolves a name is this machine's.
    fn install_remote_servers(
        &mut self,
        servers: std::collections::BTreeMap<
            String,
            hanafubuki_agent_app_server_client::RemoteServer,
        >,
    ) {
        if !self.bridge.drives_local() {
            return;
        }
        self.bridge.replace_remote_servers(servers);
        self.chat_widget
            .set_remote_servers(self.bridge.remote_server_names());
    }

    /// What a named server answered for a record's Provider or model field:
    /// the picker waiting for it takes the list (or why it got none).
    pub(super) fn server_options(
        &mut self,
        options: crate::agent_bridge::remote_servers::ServerOptions,
    ) {
        if let Some(center) = self.workspace.settings.as_mut() {
            center.server_options(options);
        }
        self.schedule_frame(Instant::now());
    }

    /// Asks, behind what is queued, whether the page that is a command's
    /// views still shows one: after a key it took, after it opened, and
    /// after a reply, which may end its last view (a login done).
    pub(crate) fn queue_settings_page_check(&mut self) {
        let Some(center) = self.workspace.settings.as_mut() else {
            return;
        };
        if center.hosted_command().is_none() {
            return;
        }
        let check = center.next_page_check();
        self.app_event_tx
            .untagged()
            .send(AppEvent::Workspace(WorkspaceEvent::SettingsPageCheck(
                check,
            )));
    }

    /// The page that is a command's views closes with its last view.
    pub(super) fn check_settings_page(&mut self, check: u64) {
        let Some(center) = self.workspace.settings.as_mut() else {
            return;
        };
        if !center.is_latest_page_check(check) {
            return;
        }
        if let Some(command) = center.hosted_command() {
            if !self.chat_widget.has_command_view(command) {
                center.hosted_closed();
                self.run_settings_requests_quietly();
            }
        }
    }

    /// Closes the center, when it is open.
    pub(crate) fn close_settings_center<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) {
        if self.workspace.settings.take().is_some() {
            self.leave_alt_screen(tui);
        }
    }

    /// Carries out what the center asked.
    pub(super) fn run_settings_requests<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) {
        let Some(center) = self.workspace.settings.as_mut() else {
            return;
        };
        for request in center.take_requests() {
            match request {
                CenterRequest::Close => return self.close_settings_center(tui),
                request => self.run_settings_request(request),
            }
        }
    }

    /// [`Self::run_settings_requests`] where the center cannot ask to
    /// close.
    fn run_settings_requests_quietly(&mut self) {
        let requests = self
            .workspace
            .settings
            .as_mut()
            .map(SettingsCenter::take_requests)
            .unwrap_or_default();
        for request in requests {
            self.run_settings_request(request);
        }
    }

    fn run_settings_request(&mut self, request: CenterRequest) {
        match request {
            CenterRequest::CopyValue => {
                if let Some(center) = self.workspace.settings.as_mut() {
                    if let Some(value) = center.inspected() {
                        let result = self
                            .clipboard
                            .copy(value)
                            .map(|status| status.message(value.chars().count()));
                        center.report(result);
                    }
                }
            }
            CenterRequest::Reveal(field) => {
                let value = self.bridge.read_secret(field);
                if let Some(center) = self.workspace.settings.as_mut() {
                    center.revealed(value);
                }
            }
            CenterRequest::Call(id, call) => self.bridge.catalog_call(id, call),
            CenterRequest::AskServer { server, provider } => {
                if let Err(error) = self.bridge.ask_server(server.clone(), provider) {
                    let options = crate::agent_bridge::remote_servers::ServerOptions {
                        server,
                        provider: None,
                        result: Err(error),
                    };
                    if let Some(center) = self.workspace.settings.as_mut() {
                        center.server_options(options);
                    }
                }
            }
            CenterRequest::Extension(choice) => {
                self.workspace.settings = None;
                self.run_extension(choice, String::new());
            }
            CenterRequest::OpenPage(page, record) => {
                self.chat_widget.open_settings_page(page, record);
                self.queue_settings_page_check();
            }
            CenterRequest::OpenModel(provider, setting) => {
                self.chat_widget.open_settings_model(provider, setting);
                self.queue_settings_page_check();
            }
            CenterRequest::ClosePage(command) => self.chat_widget.close_settings_page(command),
            CenterRequest::Close => {}
        }
    }
}

impl super::Workspace {
    pub(in crate::app) fn set_vim_enabled(&mut self, enabled: bool) {
        for parked in self
            .second
            .iter_mut()
            .chain(&mut self.hidden)
            .map(|s| &mut s.parked)
            .chain(self.child.iter_mut().map(|s| &mut s.parked))
        {
            parked.chat_widget.set_vim_enabled(enabled);
        }
    }
    pub(in crate::app) fn apply_display_preferences(
        &mut self,
        preferences: &hanafubuki_agent_settings_types::AgentTuiPreferences,
    ) {
        for parked in self
            .second
            .iter_mut()
            .chain(&mut self.hidden)
            .map(|s| &mut s.parked)
            .chain(self.child.iter_mut().map(|s| &mut s.parked))
        {
            let mut updated = parked.chat_widget.preferences().clone();
            if updated.group_tool_calls != preferences.group_tool_calls {
                parked
                    .tail
                    .regroup(&mut parked.transcript_cells, preferences.group_tool_calls);
            }
            updated.agents_grouping = preferences.agents_grouping;
            updated.composer_stars = preferences.composer_stars;
            updated.vim_mode_default = preferences.vim_mode_default;
            updated.question_esc_back = preferences.question_esc_back;
            updated.right_click_paste = preferences.right_click_paste;
            updated.copy_on_select = preferences.copy_on_select;
            updated.copy_on_select_clear_selection = preferences.copy_on_select_clear_selection;
            updated.mouse_scroll_speed = preferences.mouse_scroll_speed;
            updated.disable_paste_burst = preferences.disable_paste_burst;
            updated.group_tool_calls = preferences.group_tool_calls;
            updated.collapse_turn_details = preferences.collapse_turn_details;
            parked.chat_widget.set_preferences(updated);
        }
    }
}

// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).
// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use super::App;
use crate::terminal_detection::{self, TerminalName};
use hanafubuki_agent_settings_types::AgentRightClickPaste;

pub(super) struct Environment {
    pub(super) forwards_copy: bool,
    pub(super) terminal: TerminalName,
    pub(super) ssh: bool,
    pub(super) wsl: bool,
}

impl Environment {
    pub(super) fn detect() -> Self {
        let terminal = terminal_detection::terminal_info();
        Self {
            forwards_copy: terminal_detection::forwards_copy_shortcut(
                &terminal,
                std::env::var("TERM_PROGRAM_VERSION").ok().as_deref(),
            ),
            terminal: terminal.name,
            ssh: crate::transcript_mode::is_ssh_session(),
            wsl: crate::clipboard::paste::is_probably_wsl(),
        }
    }

    pub(super) fn paste(&self, mode: AgentRightClickPaste) -> bool {
        if self.ssh || self.terminal == TerminalName::VsCode || cfg!(target_os = "android") {
            return false;
        }
        match mode {
            AgentRightClickPaste::Off => false,
            AgentRightClickPaste::On => true,
            AgentRightClickPaste::Auto => {
                cfg!(any(target_os = "windows", target_os = "linux"))
                    && !(self.wsl && self.terminal == TerminalName::Unknown)
            }
        }
    }
}
use crate::{pager_overlay::Overlay, tui::Tui};
use ratatui::{backend::Backend, crossterm::event::MouseEvent};
use std::io::{self, Write};

impl App {
    pub(super) fn mouse_settings(&self) -> crate::text_selection::MouseSettings {
        crate::text_selection::MouseSettings::new(
            self.chat_widget.preferences(),
            self.mouse_env.forwards_copy,
        )
    }
    pub(super) fn copy_composer_selection(
        &mut self,
        point: Option<ratatui::layout::Position>,
    ) -> bool {
        let Some(text) = self.chat_widget.selected_text(point) else {
            return false;
        };
        if self.clipboard.copy(&text) == Ok(crate::clipboard::CopyStatus::Confirmed) {
            self.chat_widget.clear_selection();
        }
        true
    }

    pub(super) fn cancel_workspace_gesture(&mut self) {
        self.chat_widget.cancel_footer_press();
        self.workspace.hud_press.cancel();
        match self.overlay.as_mut() {
            Some(Overlay::Transcript(view)) => view.press.cancel(),
            Some(Overlay::Static(view)) => view.press.cancel(),
            _ => {}
        }
        self.cancel_behind_modal();
    }

    pub(super) fn cancel_behind_modal(&mut self) {
        self.workspace.back_press.cancel();
        self.workspace.sidebar.cancel_press();
        self.workspace.side_divider.cancel_drag();
        self.workspace.center_dock.resize.cancel_drag();
        self.workspace.center_dock.press.cancel();
        if let Some(center) = self.workspace.agents_mut() {
            center.cancel_press();
            center.divider.cancel_drag();
        }
        self.transcript_view.cancel_pointer();
        self.chat_widget.cancel_input_drag();
    }

    fn conversation_mouse<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        mouse: MouseEvent,
    ) {
        let settings = self.mouse_settings();
        let (action, file) = self.transcript_view.mouse_with_links(
            mouse,
            &self.transcript_cells,
            settings,
            &mut self.clipboard,
        );
        if let Some(file) = file {
            self.choose_file(tui, file);
        } else if let Some(action) = action {
            self.apply_view_action(action);
        }
    }

    fn picker_mouse(&mut self, mouse: MouseEvent) -> bool {
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        let handled = self.chat_widget.handle_picker_mouse(mouse);
        if handled
            && mouse.kind == MouseEventKind::Up(MouseButton::Left)
            && self.mouse_settings().copy
        {
            if let Some(text) = self.chat_widget.selected_text(None) {
                let _ = self.clipboard.copy(&text);
            }
        }
        handled
    }

    pub(super) fn handle_mouse<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        mouse: MouseEvent,
    ) {
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        if tui.observe_hover(mouse) {
            self.schedule_frame(std::time::Instant::now());
        }
        if let Some(Overlay::Trajectory(view)) = &mut self.overlay {
            view.mouse(mouse, &mut self.clipboard);
            self.sync_trajectory(tui);
            self.schedule_frame(std::time::Instant::now());
            return;
        }
        if let Some(picker) = self.resume_picker.as_mut() {
            if let Some(key) = picker.pointer_event(mouse) {
                self.handle_key_event(tui, key, std::time::Instant::now());
            }
            return;
        }
        if let Some(Overlay::Static(view)) = &mut self.overlay {
            if let Some(key) = view.mouse(mouse) {
                self.handle_key_event(tui, key, std::time::Instant::now());
            }
            return;
        }
        if self.handle_tasks_mouse(tui, mouse) || self.handle_settings_mouse(tui, mouse) {
            self.clear_composer_prediction_on_press(&mouse);
            return;
        }
        if self.overlay.is_none() {
            if self.chords.leader_pending().is_some() {
                if let Some(hud) = self
                    .workspace
                    .layout
                    .as_ref()
                    .and_then(|layout| layout.hud.as_ref())
                {
                    if let Some(stroke) = self.workspace.hud_press.click(mouse, &hud.hits) {
                        self.handle_key_event(tui, stroke.event(), std::time::Instant::now());
                    } else if matches!(mouse.kind, MouseEventKind::Down(_))
                        && self.workspace.hud_press.origin().is_none()
                    {
                        self.chords.clear();
                        self.cancel_workspace_gesture();
                        self.schedule_frame(std::time::Instant::now());
                    }
                    self.clear_composer_prediction_on_press(&mouse);
                    return;
                }
            }
            if self.chat_widget.modal_open() {
                self.clear_composer_prediction_on_press(&mouse);
                self.cancel_behind_modal();
                if mouse.kind != MouseEventKind::Down(MouseButton::Right)
                    || !self.copy_composer_selection(Some((mouse.column, mouse.row).into()))
                {
                    self.picker_mouse(mouse);
                }
                return;
            }
            if !self.workspace.sidebar.confirming()
                && matches!(
                    mouse.kind,
                    MouseEventKind::Down(MouseButton::Left)
                        | MouseEventKind::Up(MouseButton::Left)
                        | MouseEventKind::Drag(MouseButton::Left)
                )
            {
                let back = self
                    .workspace
                    .layout
                    .as_ref()
                    .and_then(|layout| layout.back)
                    .filter(|area| area.contains((mouse.column, mouse.row).into()))
                    .map(|_| super::workspace::PaneAction::FocusMain);
                if let Some(action) = self.workspace.back_press.update(mouse, back) {
                    self.pane_action(tui, action);
                    self.clear_composer_prediction_on_press(&mouse);
                    return;
                }
                if self.workspace.back_press.origin().is_some() {
                    self.clear_composer_prediction_on_press(&mouse);
                    return;
                }
            }
            if matches!(
                mouse.kind,
                MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
            ) {
                if self.transcript_view.captures_pointer() {
                    return self.conversation_mouse(tui, mouse);
                }
                if self.continue_document_selection(mouse) {
                    return;
                }
                if self.chat_widget.dragging_input() {
                    self.picker_mouse(mouse);
                    return;
                }
            }
        }
        if self.overlay.is_none()
            && self.workspace.can_resize()
            && self.chat_widget.no_modal_or_popup_active()
            && !self
                .workspace
                .agents_mut()
                .is_some_and(|center| center.divider.dragging())
            && (self.workspace.side_divider.mouse(mouse)
                || self.workspace.center_dock.resize.mouse(mouse))
        {
            if self.workspace.center_dock.resize.dragging() {
                self.workspace.center_dock.inner_focus = false;
            }
            self.workspace.center_dock.press.cancel();
            if let Some(center) = self.workspace.agents_mut() {
                center.cancel_press();
            }
            self.workspace.sidebar.cancel_pointer();
            self.schedule_frame(std::time::Instant::now());
            return;
        }
        if self.overlay.is_none() && self.workspace.sidebar.observe_pointer(mouse) {
            self.schedule_frame(std::time::Instant::now());
        }
        if !self.workspace.sidebar.confirming() && self.handle_agents_mouse(tui, mouse) {
            self.clear_composer_prediction_on_press(&mouse);
            if mouse.kind != MouseEventKind::Moved {
                self.workspace.sidebar.cancel_press();
            }
            return;
        }
        if self.overlay.is_none()
            && (self.sidebar_mouse(tui, mouse) || self.handle_workspace_mouse(mouse))
        {
            self.clear_composer_prediction_on_press(&mouse);
            return;
        }
        if self.overlay.is_none()
            && mouse.kind == MouseEventKind::Down(MouseButton::Right)
            && mouse.modifiers.is_empty()
        {
            if self.copy_composer_selection(Some((mouse.column, mouse.row).into())) {
                return;
            }
            if self.mode.is_owned()
                && !self.workspace.center_dock.focused
                && !self.workspace.sidebar.owns_input()
                && !self.transcript_view.has_active_interaction()
                && self.chat_widget.selected_text(None).is_none()
                && self
                    .mouse_env
                    .paste(self.chat_widget.preferences().right_click_paste)
                && self.chat_widget.no_modal_or_popup_active()
            {
                self.chat_widget
                    .paste_clipboard(crate::clipboard::reading::Trigger::RightClick);
                return;
            }
        }
        if self.overlay.is_none() && self.picker_mouse(mouse) {
            return;
        }
        if !self.mode.is_owned() && !self.alt_screen_open() {
            return self.handle_tail_mouse(mouse);
        }
        let settings = self.mouse_settings();
        if let Some(Overlay::Transcript(transcript)) = self.overlay.as_mut() {
            if let Some(key) = transcript.footer_mouse(mouse) {
                self.handle_key_event(tui, key, std::time::Instant::now());
            } else if transcript.press.origin().is_none() {
                if let Some(action) = transcript.handle_mouse(mouse, settings, &mut self.clipboard)
                {
                    self.apply_view_action(action);
                }
            }
        } else if self.using_owned_view() {
            self.conversation_mouse(tui, mouse);
        }
    }

    fn clear_composer_prediction_on_press(&mut self, mouse: &MouseEvent) {
        use ratatui::crossterm::event::MouseEventKind;
        if matches!(
            mouse.kind,
            MouseEventKind::Down(_) | MouseEventKind::Drag(_)
        ) {
            self.chat_widget.clear_composer_prediction();
        }
    }
}

// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! Command availability and the views opened by disabled commands.
use super::BottomPane;
impl BottomPane {
    pub(crate) fn extension_picker(&mut self, name: &str, mut view: super::ListSelectionView) {
        self.close_command_views(name);
        view.extension = Some(name.into());
        self.push_view(Box::new(view));
    }

    pub(crate) fn extension_view(&mut self, name: &str, mut view: crate::report_view::ReportView) {
        self.close_command_views(name);
        view.extension = Some(name.into());
        self.push_view(Box::new(view));
    }
    pub(crate) fn refresh_extension_views(&mut self) {
        let before = self.view_stack.len();
        self.view_stack.retain(|view| {
            view.command().is_none_or(|name| {
                !name.contains(':') || crate::commands::directory::lookup(name).is_some()
            })
        });
        if self.view_stack.len() != before && self.view_stack.is_empty() {
            self.on_active_view_complete();
        }
        self.composer.sync_popups();
        self.request_redraw();
    }

    pub(crate) fn set_windows_setup(&mut self, supported: bool) {
        self.composer.set_windows_setup(supported);
    }

    /// The configured servers `/remote` may switch to, by name.
    pub(crate) fn set_remote_servers(&mut self, servers: Vec<String>) {
        self.composer.set_remote_servers(servers);
    }

    /// Turns `/name` off for the rest of the run: its views close, the
    /// popup leaves it out, and typing it says it is off.
    pub(crate) fn disable_command(&mut self, name: &'static str) {
        self.composer.disable_command(name);
        let before = self.view_stack.len();
        self.view_stack.retain(|view| view.command() != Some(name));
        if self.view_stack.len() != before && self.view_stack.is_empty() {
            self.on_active_view_complete();
        }
        self.request_redraw();
    }

    pub(crate) fn command_disabled(&self, name: &str) -> bool {
        self.composer.command_disabled(name)
    }

    /// Whether `/name` runs in this conversation.
    pub(crate) fn command_allowed(&self, name: &str) -> bool {
        self.composer.command_allowed(name)
    }

    /// Limits the commands the composer runs to `scope`.
    pub(crate) fn set_command_scope(&mut self, scope: Option<&[&'static str]>) {
        self.composer.set_command_scope(scope);
    }
}

// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The slash commands' dispatch (Codex's `dispatch_command`), each
//! command run as an isolated module, and what the chat does with what
//! they found: a session opened (and its transcript replayed), the model
//! picker and the reports.

use hanafubuki_agent_foundation::panic::catch_panic;
use hanafubuki_agent_settings_types::AgentProviderRegistrySettings as AgentProviderRegistrySnapshot;

use super::input_queue::Ending;
use super::ChatWidget;
use crate::agent_bridge::{
    setup_needed, ReviewEnd, ReviewReply, SettingsReply, SetupNeeded, TurnUpdate, Warning,
    WarningSource,
};
use crate::app::WorkspaceEvent;
use crate::app_event::{AppEvent, Op};
use crate::bottom_pane::BottomPaneView;
use crate::commands::{self, CommandContext, CommandSpec, CommandStep};
use crate::history_cell;
use crate::settings_center::PageOverride;

impl ChatWidget {
    pub(crate) fn maintenance_snapshot(&mut self, snapshot: commands::maintenance::Snapshot) {
        self.bottom_pane.offer_command_reply(
            commands::maintenance::MAINTENANCE.name,
            commands::CommandReply::Maintenance(Box::new(snapshot)),
        );
    }

    pub(crate) fn show_server_version(
        &mut self,
        server: &str,
        local: bool,
        pid: Option<u32>,
        allow_force: bool,
    ) {
        let cli = commands::maintenance::TUI_VERSION;
        if server == cli {
            return;
        }
        if !local {
            self.add_info_message(format!(
                "Remote server {server} · CLI {cli}. Manage updates on the server host."
            ));
            return;
        }
        if commands::maintenance::newer(cli, server) {
            if let Some(pid) = pid {
                self.bottom_pane.show_command_selection_view(
                    "remote",
                    crate::daemon_prompt::choices(server, None, pid, allow_force),
                );
                self.request_redraw();
            } else {
                self.add_info_message(format!("Local daemon {server} · CLI {cli}. Restart the daemon on its host to use the current CLI."));
            }
        }
    }

    pub(crate) fn confirm_force_restart(&mut self, pid: u32) {
        self.bottom_pane
            .show_command_selection_view("remote", crate::daemon_prompt::force_confirmation(pid));
        self.request_redraw();
    }

    pub(crate) fn apply_mention_usage(&mut self, recent: &[String]) {
        self.bottom_pane.mention_usage(recent);
    }

    pub(crate) fn refresh_extension_views(&mut self) {
        self.bottom_pane.refresh_extension_views();
        self.sync_warning_count();
    }
    pub(crate) fn extension_picker(
        &mut self,
        name: &str,
        params: crate::bottom_pane::SelectionViewParams,
    ) {
        self.bottom_pane.extension_picker(
            name,
            crate::bottom_pane::ListSelectionView::new(params, self.app_event_tx.clone()),
        );
    }

    pub(crate) fn extension_view(&mut self, name: &str, view: crate::report_view::ReportView) {
        self.bottom_pane.extension_view(name, view);
    }

    pub(crate) fn command_available(&mut self, name: &str) -> bool {
        if self.bottom_pane.command_allowed(name) {
            return true;
        }
        if self.bottom_pane.command_disabled(name) {
            return false;
        }
        let message = self
            .bottom_pane
            .composer
            .access
            .notice()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("'/{name}' is unavailable here."));
        self.add_error_message(message);
        false
    }

    pub(crate) fn dispatch_choice(
        &mut self,
        choice: std::sync::Arc<commands::Choice>,
        args: crate::user_message::UserMessage,
    ) {
        if !choice.is_current() {
            self.add_error_message(format!("'/{}' is no longer available here.", choice.name));
            return;
        }
        if !self.command_available(&choice.name) {
            return;
        }
        let name = choice.name.clone();
        if matches!(choice.target, commands::directory::Target::Builtin) {
            if let Some(spec) = commands::find(&choice.name) {
                if self.refuses_during_task(spec, &args.text) {
                    return;
                }
                match spec.name {
                    "plan" if !args.is_empty() => self.enter_plan(args),
                    "side" => self
                        .app_event_tx
                        .send(AppEvent::Workspace(commands::side_event(args))),
                    _ => self.dispatch_available(spec, args.text),
                }
            }
        } else {
            self.app_event_tx
                .send(AppEvent::UiCommand(choice, args.text));
        }
        self.app_event_tx.send(AppEvent::RecordCommand(name));
    }

    pub(crate) fn dispatch_command(&mut self, command: &'static CommandSpec, args: String) {
        if !self.command_available(command.name) || self.refuses_during_task(command, &args) {
            return;
        }
        self.dispatch_available(command, args);
    }

    fn dispatch_available(&mut self, command: &'static CommandSpec, args: String) {
        if command.needs_session && !self.bottom_pane.command_disabled(command.name) {
            self.app_event_tx.send(AppEvent::Op(Op::EnsureSession));
        }
        self.run_command(command, |context| (command.dispatch)(context, &args));
    }

    /// Whether `command` waits for the task (or the messages waiting) to
    /// end, which the transcript is told.
    pub(super) fn refuses_during_task(&mut self, command: &CommandSpec, args: &str) -> bool {
        let refused = self.bottom_pane.composer.access.notice().is_none()
            && !command.available_during_task(args)
            && (self.is_task_running()
                || (self.app_event_tx.queued.is_none() && self.has_pending_input()));
        if refused {
            let message = format!(
                "'/{}' is disabled while a task is in progress.",
                command.name
            );
            self.show_result(command.name, history_cell::new_error_event(message));
            self.request_redraw();
        }
        refused
    }

    /// Runs `call` as `command`'s: a panic in it turns the command off
    /// instead of ending the interface. A command turned off runs nothing.
    pub(super) fn run_command(
        &mut self,
        command: &'static CommandSpec,
        call: impl FnOnce(&mut CommandContext<'_>),
    ) {
        if self.bottom_pane.command_disabled(command.name) {
            return;
        }
        let mut context = CommandContext::new(
            command,
            &self.app_event_tx,
            &mut self.bottom_pane,
            self.mode,
            self.owned_transcript,
            &self.appearance,
            &self.preferences,
        );
        if let Err(message) = catch_panic(|| call(&mut context)) {
            self.command_failed(command.name, &message);
        }
        self.request_redraw();
    }

    /// Shows the views of a page of the settings center, as its command's.
    pub(crate) fn open_settings_page(
        &mut self,
        page: &'static PageOverride,
        record: Option<String>,
    ) {
        self.run_command(page.command, |context| {
            (page.open)(context, record.as_deref())
        });
    }

    pub(crate) fn open_settings_model(
        &mut self,
        provider: String,
        setting: crate::commands::providers::ModelSetting,
    ) {
        use crate::commands::providers::{open_model_picker, PROVIDERS};
        self.run_command(&PROVIDERS, |ctx| {
            open_model_picker(ctx, provider, Some(setting))
        });
    }

    /// A command's next view, which one of its views asked for.
    pub(crate) fn run_command_step(&mut self, step: CommandStep) {
        if let Some(command) = commands::find(&step.command) {
            self.run_command(command, step.run);
        }
    }

    /// `command`'s view, when it is the one open.
    pub(crate) fn command_view(&self, command: &str) -> Option<&dyn BottomPaneView> {
        self.bottom_pane.command_view(command)
    }

    pub(crate) fn report_request(&self, name: &str) -> Option<uuid::Uuid> {
        self.bottom_pane.report_request(name)
    }

    pub(crate) fn report_open(&self) -> bool {
        self.bottom_pane.report_open()
    }

    /// Whether a view of `command` is open.
    pub(crate) fn has_command_view(&self, command: &str) -> bool {
        self.bottom_pane.has_command_view(command)
    }

    pub(crate) fn close_settings_page(&mut self, command: &str) {
        self.bottom_pane.close_command_views(command);
    }

    /// Opens the settings center at the Providers, to set one up and choose
    /// the model.
    pub(super) fn open_setup(&mut self) {
        self.app_event_tx
            .send(AppEvent::Workspace(WorkspaceEvent::OpenSettings {
                target: Some(commands::PROVIDERS.name.to_string()),
                record: None,
            }));
    }

    /// The Providers as the settings center left them: whether a first
    /// message still needs one set up.
    pub(crate) fn provider_registry_changed(&mut self, registry: &AgentProviderRegistrySnapshot) {
        if !self.session_open {
            self.setup_needed = setup_needed(registry, self.model_override);
        }
    }

    /// The views of commands that panicked since the last look (drawing
    /// them, or handling a key): those commands are turned off.
    pub(crate) fn set_windows_setup(&mut self, supported: bool) {
        self.bottom_pane.set_windows_setup(supported);
    }

    /// The configured servers `/remote` may switch to, by name.
    pub(crate) fn set_remote_servers(&mut self, servers: Vec<String>) {
        self.bottom_pane.set_remote_servers(servers);
    }

    pub(crate) fn reap_failed_views(&mut self) {
        for failure in self.bottom_pane.take_view_failures() {
            self.command_failed(failure.command, &failure.message);
        }
    }

    /// `/name` panicked: it is turned off for the rest of the run, its
    /// views closed, and the transcript and the warnings say so.
    fn command_failed(&mut self, name: &'static str, message: &str) {
        self.bottom_pane.disable_command(name);
        let warning =
            format!("'/{name}' failed and is turned off for the rest of this run: {message}");
        self.add_to_history(history_cell::new_error_event(warning.clone()));
        self.warnings
            .push(Warning::new(WarningSource::Interface, warning));
        self.sync_warning_count();
        self.request_redraw();
    }

    /// A review holds the messages sent meanwhile, as a turn that cannot
    /// be steered; its end settles them as a turn's end does.
    fn on_review_reply(&mut self, reply: ReviewReply) {
        let ending = match &reply {
            ReviewReply::Started(_) => {
                self.input_queue.review_started();
                None
            }
            ReviewReply::Ended(ReviewEnd::Cancelled) => Some(Ending::Interrupted),
            ReviewReply::Ended(_) => Some(Ending::Finished),
            _ => None,
        };
        self.run_command(&commands::REVIEW, |context| {
            commands::review::on_reply(context, reply)
        });
        if let Some(ending) = ending {
            self.input_queue.review_ended(ending);
            self.advance_input_queue();
        }
    }

    pub(crate) fn has_blocking_request(&self) -> bool {
        self.bottom_pane.has_blocking_request()
    }

    pub(crate) fn show_result(
        &mut self,
        name: &'static str,
        cell: impl history_cell::HistoryCell + 'static,
    ) {
        if self.app_event_tx.from_selection {
            self.add_to_history(cell);
        } else if self.report_request(name).is_some() {
            self.open_result(name, Box::new(cell));
        } else {
            self.app_event_tx
                .send(AppEvent::CommandReport(name, Box::new(cell)));
        }
    }

    pub(crate) fn open_result(
        &mut self,
        name: &'static str,
        cell: Box<dyn history_cell::HistoryCell>,
    ) {
        self.bottom_pane.push_report(
            name,
            Box::new(crate::report_view::ReportView::cell(
                name,
                cell,
                self.app_event_tx.clone(),
            )),
        );
        self.request_redraw();
    }

    fn report_reply(
        &mut self,
        name: &'static str,
        id: uuid::Uuid,
        pages: Result<Vec<crate::report_view::ReportPage>, String>,
    ) {
        let pages = pages.unwrap_or_else(|message| {
            vec![crate::report_view::ReportPage::lines(
                "Error",
                vec![message.into()],
            )]
        });
        self.bottom_pane
            .offer_command_reply(name, commands::CommandReply::Report(id, pages));
        self.request_redraw();
    }

    /// What the commands found; an update of the turn is handed back.
    pub(super) fn handle_command_update(&mut self, update: TurnUpdate) -> Option<TurnUpdate> {
        match update {
            TurnUpdate::Diff(text) => self.show_result("diff",history_cell::PlainHistoryCell::new(crate::diff_render::git_diff_lines(&text))),
            TurnUpdate::SessionOpened(opened) => self.on_session_opened(opened),
            TurnUpdate::ModelList(update) => self.run_command(&commands::MODEL, |context| {
                commands::on_model_list(context, update)
            }),
            TurnUpdate::ModelChanged(model) => {
                self.session_open = true;
                self.setup_needed = SetupNeeded::default();
                self.appearance.values_mut().model = model.clone();
                // The header under the conversation names the model too, and
                // two places disagreeing is worse than either being wrong.
                if let Some(header) = &self.session_header {
                    header.set_model(model.clone());
                }
                self.sync_status_line();
                let changed = if self.bottom_pane.is_task_running() {
                    format!("Model will change to {model} on the next model request")
                } else {
                    format!("Model changed to {model}")
                };
                self.show_result("model",history_cell::new_info_event(
                    changed,
                    None,
                ))
            }
            TurnUpdate::EffortChoices(choices) => self.run_command(&commands::EFFORT, |context| {
                commands::show_effort_choices(context, choices)
            }),
            TurnUpdate::EffortChanged(effort) => {
                let changed = if self.bottom_pane.is_task_running() {
                    match effort {
                        Some(effort) => {
                            format!("Reasoning effort will be set to {effort} on the next model request")
                        }
                        None => "Reasoning effort will be set to the Provider's default on the next model request"
                            .to_string(),
                    }
                } else {
                    match effort {
                        Some(effort) => format!("Reasoning effort set to {effort}"),
                        None => "Reasoning effort set to the Provider's default".to_string(),
                    }
                };
                self.add_info_message(changed)
            }
            TurnUpdate::EffortUnchanged(why) => {
                self.add_info_message(why)
            }
            TurnUpdate::LearnedModelFactsForgotten { model, forgotten } => {
                self.show_result("model",history_cell::new_info_event(
                    if forgotten {
                        format!("Forgot what the Provider's refusals taught of {model}; its next turn takes what else is known.")
                    } else {
                        format!("Nothing was learned of {model} to forget.")
                    },
                    None,
                ))
            }
            TurnUpdate::RoleChoices(choices) => self.run_command(&commands::ROLE, |context| {
                commands::show_role_choices(context, choices)
            }),
            TurnUpdate::RoleChanged(role) => self.show_result("role",history_cell::new_info_event(
                format!("Role set to {}", role.as_deref().unwrap_or("default")),
                None,
            )),
            TurnUpdate::SessionStatus(status) => self.set_session_status(*status),
            TurnUpdate::ModeChanged(mode) => {
                self.mode = mode;
                self.sync_status_line();
                self.show_result("mode", history_cell::new_info_event(
                    format!("Mode set to {}", commands::mode_name(mode)),
                    None,
                ));
            }
            TurnUpdate::ThreadProgress(id,progress)=>{
                self.report_reply("threads",id,progress.map(|v|vec![super::threads::progress_page(*v)]));
            }
            TurnUpdate::StatusReport(id, report) => {
                self.report_reply("status", id, report.map(|r|history_cell::new_status_output(&r).pages()));
            }
            TurnUpdate::ContextReport(id, report) => {
                self.report_reply("context", id, report.map(|r|history_cell::new_context_output(&r).pages()));
            }
            TurnUpdate::ProviderModels(models) => {
                self.run_command(&commands::PROVIDERS, |context| {
                    commands::providers::on_models(context, models)
                })
            }
            TurnUpdate::Mcp(reply) => self.run_command(&commands::MCP, |context| {
                commands::mcp::on_reply(context, reply)
            }),
            TurnUpdate::Mentions {catalog,..} => self.bottom_pane.mention_catalog(catalog),
            TurnUpdate::MentionTasks { query,candidates,.. } => self.bottom_pane.mention_tasks(query,candidates),
            TurnUpdate::Skills(catalog) => {
                self.show_result("skills",history_cell::new_skills_output(&catalog))
            }
            TurnUpdate::Settings(SettingsReply::Warnings(warnings)) => self.show_warnings(warnings),
            TurnUpdate::Settings(reply) => {
                let command = match &reply {
                    SettingsReply::Themes(..) => &commands::THEME,
                    _ => &commands::MEMORIES,
                };
                self.run_command(command, |context| commands::on_settings_reply(context, reply))
            }
            TurnUpdate::RenameFailed { title, error } => {
                self.add_error_message(error);
                self.bottom_pane.restore_draft(crate::user_message::UserMessage::interactive(format!("/rename {title}")));
            }
            TurnUpdate::Session(reply) => {
                // `/cd` and `/worktree` moved: the header under the
                // conversation names the new directory, and so does the
                // next session's.
                if let Some(directory) = reply.working_directory() {
                    let directory = directory.display().to_string();
                    self.directory = directory.clone();
                    if let Some(header) = &self.session_header {
                        header.set_directory(directory.clone());
                    }
                    // The footer's `current-dir` reads the appearance, which
                    // was given the launch directory once and never told
                    // otherwise. One value, one source: the chat's.
                    self.appearance.values_mut().directory = directory;
                    self.sync_status_line();
                }
                if let Some(command) = commands::session_reply_command(&reply) {
                    self.run_command(command, |context| {
                        commands::on_session_reply(context, reply)
                    })
                }
            }
            TurnUpdate::Review(reply) => self.on_review_reply(reply),
            TurnUpdate::Goal(reply) => self.run_command(&commands::GOAL, |context| {
                commands::goal::on_reply(context, reply)
            }),
            TurnUpdate::Subagents(reply) => self.run_command(&commands::SUBAGENTS, |context| {
                commands::subagents::on_reply(context, reply)
            }),
            TurnUpdate::Hooks(reply) => {
                if let Some(warning) = commands::hooks::startup_warning(&reply) {
                    self.warnings
                        .push(Warning::new(WarningSource::Hooks, warning));
                }
                self.run_command(&commands::HOOKS, |context| {
                    commands::hooks::on_reply(context, reply)
                })
            }
            TurnUpdate::Plugins(reply) => self.run_command(&commands::PLUGINS, |context| {
                commands::plugins::on_reply(context, reply)
            }),
            update => return Some(update),
        }
        None
    }
}

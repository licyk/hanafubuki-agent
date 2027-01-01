use std::collections::BTreeMap;
use std::sync::Arc;

use hanafubuki_agent_app_server_protocol::extensions::{
    ActionArgument, ActionCatalog, ActionContinuation, ActionInput, InvokeExtension,
};
use hanafubuki_agent_foundation::terminal_text::render_plain_text;
use hanafubuki_agent_ui_host::{ActionOutcome, ExtensionReport, Intent, UiContext};
use ratatui::text::Line;

use super::App;
use crate::commands::{directory::Target, Choice};
use crate::report_view::{ReportPage, ReportView};

impl App {
    pub(super) fn install_extensions(&mut self, result: Result<ActionCatalog, String>) {
        match result {
            Ok(catalog) => {
                if crate::commands::directory::replace_peer(catalog) {
                    self.refresh_extension_views();
                }
            }
            Err(error) => self.show_update(super::TurnUpdate::Error(error)),
        }
    }

    pub(super) fn install_status_widgets(
        &mut self,
        result: Result<hanafubuki_agent_ui_host::StatusWidgetCatalog, String>,
    ) {
        if let Ok(catalog) = result {
            if crate::commands::status_widgets::replace(catalog) {
                self.refresh_extension_views();
            }
        }
    }

    pub(super) fn extensions_offline(&mut self) {
        crate::commands::directory::trajectory_available(false);
        crate::commands::directory::reset_peer(false);
        crate::commands::status_widgets::clear();
        self.refresh_extension_views();
    }

    pub(super) fn refresh_extension_views(&mut self) {
        self.workspace.sidebar.chooser_dirty = true;
        self.workspace.refresh_extension_views();
        self.chat_widget.refresh_extension_views();
        self.schedule_frame(std::time::Instant::now());
    }

    pub(super) fn run_extension(&mut self, choice: Arc<Choice>, args: String) {
        self.extension_step(choice, args, None)
    }

    pub(super) fn continue_extension(
        &mut self,
        choice: Arc<Choice>,
        continuation: ActionContinuation,
    ) {
        if !choice.is_current() {
            return;
        }
        let Target::Server(action, revision) = &choice.target else {
            return;
        };
        let ticket = uuid::Uuid::new_v4();
        let pending = ReportView::pending(&choice.name, ticket, self.app_event_tx.clone());
        self.chat_widget.extension_view(&choice.name, pending);
        self.bridge.invoke_extension(
            choice.clone(),
            ticket,
            InvokeExtension {
                owner: action.id.owner.clone(),
                local_id: action.id.local_id.clone(),
                revision: *revision,
                session_id: None,
                argument: ActionArgument::None,
                continuation: Some(continuation),
            },
        );
    }

    pub(super) fn extension_step(
        &mut self,
        choice: Arc<Choice>,
        args: String,
        selection: Option<String>,
    ) {
        if !choice.is_current() || !self.chat_widget.command_available(&choice.name) {
            return;
        }
        let context = UiContext {
            session_id: self.bridge.session_id().map(|id| id.value()),
            arguments: args.clone(),
            selection,
            page: match &choice.target {
                Target::Native(_, page) => page.clone(),
                _ => None,
            },
        };
        let (action, revision, text) = match &choice.target {
            Target::Builtin => return,
            Target::Native(handle, _) => match handle.run(context) {
                Ok(Intent::OpenTrajectory) => {
                    if handle.owner() == crate::plugins::trajectory::OWNER {
                        self.app_event_tx
                            .send(crate::app_event::AppEvent::Trajectory(Box::new(
                                crate::plugins::trajectory::Event::Open(choice),
                            )));
                    }
                    return;
                }
                Ok(Intent::Select { title, items }) => {
                    let rows = items
                        .into_iter()
                        .map(|item| {
                            let choice = choice.clone();
                            let args = args.clone();
                            crate::bottom_pane::SelectionItem {
                                name: render_plain_text(item.label.as_bytes()),
                                dismiss_on_select: true,
                                actions: vec![Box::new(move |tx| {
                                    tx.send(crate::app_event::AppEvent::ExtensionSelection(
                                        choice.clone(),
                                        args.clone(),
                                        item.value.clone(),
                                    ))
                                })],
                                ..Default::default()
                            }
                        })
                        .collect();
                    self.chat_widget.extension_picker(
                        &choice.name,
                        crate::bottom_pane::SelectionViewParams {
                            title: Some(render_plain_text(title.as_bytes())),
                            items: rows,
                            is_searchable: true,
                            ..Default::default()
                        },
                    );
                    return;
                }
                Ok(Intent::Builtin(name)) => {
                    if let Some(command) = crate::commands::find(&name) {
                        self.chat_widget.dispatch_command(command, args);
                    }
                    return;
                }
                Ok(Intent::Report(report)) => {
                    self.show_extension_report(&choice.name, Ok(report));
                    return;
                }
                Ok(Intent::Invoke { id, text }) => {
                    let Some((action, revision)) = crate::commands::directory::lookup(&format!(
                        "{}:{}",
                        id.owner, id.local_id
                    ))
                    .and_then(|entry| match &entry.target {
                        Target::Server(action, revision) if action.id == id => {
                            Some((Arc::clone(action), *revision))
                        }
                        _ => None,
                    }) else {
                        self.show_extension_report(
                            &choice.name,
                            Err("the server action is unavailable".into()),
                        );
                        return;
                    };
                    (action, revision, text)
                }
                Err(error) => {
                    self.show_extension_report(&choice.name, Err(error));
                    return;
                }
            },
            Target::Server(action, revision) => (
                Arc::clone(action),
                *revision,
                (action.input == ActionInput::Text).then_some(args),
            ),
        };
        let ticket = uuid::Uuid::new_v4();
        let pending = ReportView::pending(&choice.name, ticket, self.app_event_tx.clone());
        self.chat_widget.extension_view(&choice.name, pending);
        self.bridge.invoke_extension(
            choice,
            ticket,
            InvokeExtension {
                owner: action.id.owner.clone(),
                local_id: action.id.local_id.clone(),
                revision,
                session_id: None,
                argument: text.map_or(ActionArgument::None, ActionArgument::Text),
                continuation: None,
            },
        );
    }

    pub(super) fn finish_extension(
        &mut self,
        choice: Arc<Choice>,
        ticket: uuid::Uuid,
        result: Result<ActionOutcome, String>,
    ) {
        if self.chat_widget.report_request(&choice.name) != Some(ticket) {
            return;
        }
        match result {
            Ok(ActionOutcome::Select {
                title,
                items,
                continuation_token,
                ..
            }) => {
                let rows = items
                    .into_iter()
                    .map(|item| {
                        let choice = choice.clone();
                        let token = continuation_token.clone();
                        let value = item.value;
                        crate::bottom_pane::SelectionItem {
                            name: render_plain_text(item.label.as_bytes()),
                            description: item.description.map(|d| render_plain_text(d.as_bytes())),
                            dismiss_on_select: true,
                            actions: vec![Box::new(move |tx| {
                                tx.send(crate::app_event::AppEvent::ExtensionContinue(
                                    choice.clone(),
                                    ActionContinuation {
                                        continuation_token: token.clone(),
                                        selection: Some(value.clone()),
                                        ..Default::default()
                                    },
                                ))
                            })],
                            ..Default::default()
                        }
                    })
                    .collect();
                self.chat_widget.extension_picker(
                    &choice.name,
                    crate::bottom_pane::SelectionViewParams {
                        title: Some(render_plain_text(title.as_bytes())),
                        items: rows,
                        is_searchable: true,
                        ..Default::default()
                    },
                );
            }
            Ok(ActionOutcome::Confirm {
                title,
                message,
                continuation_token,
                ..
            }) => {
                let make_item = |label: &str, confirmed: bool| {
                    let choice = choice.clone();
                    let token = continuation_token.clone();
                    crate::bottom_pane::SelectionItem {
                        name: label.to_string(),
                        dismiss_on_select: true,
                        actions: vec![Box::new(move |tx| {
                            tx.send(crate::app_event::AppEvent::ExtensionContinue(
                                choice.clone(),
                                ActionContinuation {
                                    continuation_token: token.clone(),
                                    confirmed: Some(confirmed),
                                    ..Default::default()
                                },
                            ))
                        })],
                        ..Default::default()
                    }
                };
                self.chat_widget.extension_picker(
                    &choice.name,
                    crate::bottom_pane::SelectionViewParams {
                        title: Some(render_plain_text(title.as_bytes())),
                        subtitle: Some(render_plain_text(message.as_bytes())),
                        items: vec![make_item("Confirm", true), make_item("Cancel", false)],
                        is_searchable: false,
                        ..Default::default()
                    },
                );
            }
            Ok(ActionOutcome::Form {
                title,
                fields,
                submit_label,
                continuation_token,
            }) => {
                let mut defaults = BTreeMap::new();
                let mut subtitle_parts = Vec::new();
                for field in &fields {
                    if let Some(default) = &field.default_value {
                        defaults.insert(field.id.clone(), default.clone());
                    }
                    subtitle_parts.push(field.label.clone());
                }
                let choice_submit = choice.clone();
                let token = continuation_token;
                let submit = crate::bottom_pane::SelectionItem {
                    name: submit_label.unwrap_or_else(|| "Submit".to_string()),
                    dismiss_on_select: true,
                    actions: vec![Box::new(move |tx| {
                        tx.send(crate::app_event::AppEvent::ExtensionContinue(
                            choice_submit.clone(),
                            ActionContinuation {
                                continuation_token: token.clone(),
                                form_values: defaults.clone(),
                                ..Default::default()
                            },
                        ))
                    })],
                    ..Default::default()
                };
                self.chat_widget.extension_picker(
                    &choice.name,
                    crate::bottom_pane::SelectionViewParams {
                        title: Some(render_plain_text(title.as_bytes())),
                        subtitle: (!subtitle_parts.is_empty())
                            .then(|| render_plain_text(subtitle_parts.join(", ").as_bytes())),
                        items: vec![submit],
                        is_searchable: false,
                        ..Default::default()
                    },
                );
            }
            Ok(ActionOutcome::Notify { level, message }) => {
                let text = render_plain_text(message.as_bytes());
                match level {
                    hanafubuki_agent_ui_host::NotifyLevel::Error => {
                        self.chat_widget.add_error_message(text);
                    }
                    _ => self.chat_widget.add_info_message(text),
                }
            }
            Ok(other) => {
                self.show_extension_report(&choice.name, Ok(other.to_report_fallback()));
            }
            Err(error) => {
                self.show_extension_report(&choice.name, Err(error));
            }
        }
    }

    fn show_extension_report(&mut self, name: &str, result: Result<ExtensionReport, String>) {
        let clean = |text: &str| render_plain_text(text.as_bytes());
        let (title, mut pages) = match result {
            Ok(report) => (
                clean(&report.title),
                report
                    .pages
                    .into_iter()
                    .map(crate::report_view::extension_page)
                    .collect::<Vec<_>>(),
            ),
            Err(error) => (
                name.into(),
                vec![ReportPage::lines("", vec![Line::from(clean(&error))])],
            ),
        };
        if pages.is_empty() {
            pages.push(ReportPage::lines("", vec!["No entries.".into()]));
        }
        self.chat_widget.extension_view(
            name,
            ReportView::new(title, pages, self.app_event_tx.clone()),
        );
    }
}

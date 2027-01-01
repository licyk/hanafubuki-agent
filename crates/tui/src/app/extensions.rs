use super::App;
use crate::commands::{directory::Target, Choice};
use crate::report_view::{ReportPage, ReportView};
use hanafubuki_agent_app_server_protocol::extensions::{
    ActionArgument, ActionCatalog, ActionInput, InvokeExtension,
};
use hanafubuki_agent_foundation::terminal_text::render_plain_text;
use hanafubuki_agent_ui_host::{ActionOutcome, ExtensionReport, Intent, UiContext};
use ratatui::text::Line;
use std::sync::Arc;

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

    pub(super) fn refresh_extension_views(&mut self) {
        self.workspace.sidebar.chooser_dirty = true;
        self.workspace.refresh_extension_views();
        self.chat_widget.refresh_extension_views();
        self.schedule_frame(std::time::Instant::now());
    }

    pub(super) fn run_extension(&mut self, choice: Arc<Choice>, args: String) {
        self.extension_step(choice, args, None)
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
            choice.name.clone(),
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
        name: String,
        ticket: uuid::Uuid,
        result: Result<ActionOutcome, String>,
    ) {
        if self.chat_widget.report_request(&name) == Some(ticket) {
            self.show_extension_report(&name, result.map(|outcome| outcome.to_report_fallback()));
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

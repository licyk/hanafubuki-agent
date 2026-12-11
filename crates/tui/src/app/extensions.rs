use super::App;
use crate::commands::{choices, directory::Target, Choice};
use crate::report_view::{ReportPage, ReportView};
use hanafubuki_agent_app_server_protocol::extensions::{
    ActionArgument, ActionInput, InvokeExtension,
};
use hanafubuki_agent_foundation::terminal_text::render_plain_text;
use hanafubuki_agent_ui_host::{ExtensionReport, Intent, UiContext};
use ratatui::text::Line;
use std::sync::Arc;

impl App {
    pub(super) fn refresh_extension_views(&mut self) {
        self.chat_widget.refresh_extension_views();
        self.schedule_frame(std::time::Instant::now());
    }

    pub(super) fn run_extension(&mut self, choice: Arc<Choice>, args: String) {
        if !choices()
            .iter()
            .any(|current| Arc::ptr_eq(current, &choice))
        {
            return;
        }
        let context = UiContext {
            session_id: self.bridge.session_id().map(|id| id.value()),
            arguments: args.clone(),
        };
        let (action, revision, text) = match &choice.target {
            Target::Builtin => return,
            Target::Native(handle) => match handle.run(context) {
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
                    let Some((action, revision)) =
                        choices().iter().find_map(|entry| match &entry.target {
                            Target::Server(action, revision) if action.id == id => {
                                Some((action.clone(), *revision))
                            }
                            _ => None,
                        })
                    else {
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
                action.clone(),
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
                owner: action.id.owner,
                local_id: action.id.local_id,
                revision,
                session_id: None,
                argument: text.map_or(ActionArgument::None, ActionArgument::Text),
            },
        );
    }

    pub(super) fn finish_extension(
        &mut self,
        name: String,
        ticket: uuid::Uuid,
        result: Result<ExtensionReport, String>,
    ) {
        if self.chat_widget.report_request(&name) == Some(ticket) {
            self.show_extension_report(&name, result);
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
                    .map(|page| {
                        let mut lines = Vec::new();
                        for row in page.rows {
                            let text = match row.label {
                                Some(label) => format!("{label}  {}", row.text),
                                None => row.text,
                            };
                            lines
                                .extend(clean(&text).split('\n').map(|s| Line::from(s.to_owned())));
                        }
                        ReportPage::lines(clean(&page.title), lines)
                    })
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

//! Read-only links shared by incoming delegations and committed tool calls.
use super::ChatWidget;
use crate::app::WorkspaceEvent;
use crate::app_event::{AgentCommand, AppEvent};
use crate::bottom_pane::{SelectionItem, SelectionViewParams};
use crate::report_view::ReportPage;
use crate::text_formatting::strip_terminal_controls;
use hanafubuki_agent_app_server_protocol::threads::{ThreadReference, ThreadView};
use hanafubuki_agent_contracts::AgentThreadTarget;
use ratatui::style::Stylize;
use ratatui::text::Line;
use std::collections::HashSet;

impl ChatWidget {
    pub(crate) fn thread_picker(&mut self, targets: Vec<AgentThreadTarget>) {
        let mut seen = HashSet::new();
        let mut items: Vec<_> = targets
            .into_iter()
            .filter(|t| seen.insert((t.reference.clone(), t.operation_id.clone())))
            .map(|target| SelectionItem {
                name: strip_terminal_controls(&target.label),
                description: Some(format!(
                    "{} · {}",
                    target.status,
                    target.operation_id.as_deref().unwrap_or(&target.reference)
                )),
                dismiss_on_select: true,
                actions: vec![Box::new(move |tx| {
                    tx.send(AppEvent::Workspace(WorkspaceEvent::InspectThread(
                        target.clone(),
                    )))
                })],
                ..Default::default()
            })
            .collect();
        for (name, target) in [
            ("Pairing and permissions", "threadPeers"),
            ("Local thread nodes", "threadNodes"),
            ("Local collaboration", "pluginOptions.threads.localMode"),
            ("Use paired nodes", "pluginOptions.threads.peerTools"),
            ("Background wake policy", "wakeOnBackgroundTasks"),
        ] {
            items.push(SelectionItem {
                name: name.into(),
                dismiss_on_select: true,
                actions: vec![Box::new(move |tx| {
                    tx.send(AppEvent::Workspace(WorkspaceEvent::OpenSettings {
                        target: Some(target.into()),
                        record: None,
                    }))
                })],
                ..Default::default()
            });
        }
        self.bottom_pane.show_command_selection_view(
            "threads",
            SelectionViewParams {
                title: Some("Thread progress".into()),
                subtitle: Some("Read only · @thread:peer:query finds paired tasks".into()),
                items,
                ..Default::default()
            },
        );
        self.request_redraw();
    }

    pub(crate) fn inspect_thread(&mut self, target: AgentThreadTarget) {
        if let Some(command) = crate::commands::find("threads") {
            self.run_command(command, |ctx| {
                ctx.query_report(|id| AgentCommand::InspectThread(id, target))
            });
        }
    }
}

pub(super) fn progress_page(view: ThreadView) -> ReportPage {
    let address = view.address;
    let reference = ThreadReference {
        node_id: address.node_id,
        thread_id: address.thread_id,
    };
    let mut lines: Vec<Line<'static>> = vec![
        Line::from(
            format!(
                "{} · thread {}",
                address.peer.as_deref().unwrap_or("local"),
                address.thread_id
            )
            .bold(),
        ),
        Line::from(reference.to_string().dim()),
        Line::from(view.state.label().cyan()),
    ];
    if let Some(title) = view.title {
        lines.push(Line::from(strip_terminal_controls(&title)));
    }
    if let Some(receipt) = view.receipt {
        lines.push(Line::from(format!(
            "{} · {}",
            receipt.delivery.label(),
            receipt.operation_id
        )));
    }
    if let Some(outcome) = view.outcome {
        lines.push(Line::from(outcome.label().bold()));
    }
    for text in [view.delivery_error, view.answer].into_iter().flatten() {
        lines.extend(
            strip_terminal_controls(&text)
                .lines()
                .map(|l| Line::from(l.to_owned())),
        );
    }
    ReportPage::lines("Thread progress", lines)
}

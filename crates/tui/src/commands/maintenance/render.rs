//! Native settings rows and reflowing, scrollable maintenance results.

use hanafubuki_agent_app_server_protocol::maintenance::{
    CheckStatus, DiagnosticCheck, MaintenanceReport, UpdateDetails,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use super::{newer, Action, Geometry, Next, Status, View, TUI_VERSION};
use crate::daemon_prompt::{DaemonRestart, FORCE_WARNING, WAIT_FOR_WORK};
use crate::style::accent_color;
use crate::text_formatting::truncate_to_width;
use crate::wrapping::{word_wrap_lines, RtOptions};

struct Report {
    title: Line<'static>,
    body: Vec<Line<'static>>,
}

impl crate::render::renderable::Renderable for View {
    fn desired_height(&self, _: u16) -> u16 {
        u16::MAX
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let mut geo = self.geometry.borrow_mut();
        geo.area = area;
        geo.hits.clear();
        if area.is_empty() {
            return;
        }
        let width = usize::from(area.width);
        let mut rows = area.rows();
        if let Some(action) = self.confirm {
            self.render_confirmation(action, area, buf, &mut geo);
            return;
        }
        let versions = self.versions(width);
        let menu_rows = 3 + usize::from(self.snapshot.restart().is_some());
        let reserve = match self.snapshot.status {
            Status::Idle => menu_rows,
            Status::Finished(..) => 4 + usize::from(self.snapshot.follow_up().is_some()),
            Status::Running(..) => 3,
        };
        let fits_gap = usize::from(area.height) >= versions.len() + reserve + 2;
        if usize::from(area.height) >= versions.len() + reserve {
            for (text, row) in versions.into_iter().zip(&mut rows) {
                text.render(row, buf);
            }
            if fits_gap {
                rows.next();
            }
        }
        let Some(first) = rows.next() else { return };
        let body = Rect {
            y: first.y,
            height: area.bottom() - first.y,
            ..area
        };
        match &self.snapshot.status {
            Status::Idle => self.render_menu(body, buf, &mut geo),
            Status::Running(action, started) => {
                let label = match action {
                    Action::CheckUpdates => "Checking for updates",
                    Action::Update => "Installing the latest version",
                    Action::Doctor => "Running diagnostics",
                };
                let lines = [
                    Line::from(format!(
                        "{label}…  {}",
                        crate::status_indicator_widget::fmt_elapsed_compact(
                            started.elapsed().as_secs()
                        )
                    ))
                    .bold(),
                    "You can leave this page and return to see the result."
                        .dim()
                        .into(),
                ];
                for (line, row) in word_wrap_lines(lines, width).into_iter().zip(body.rows()) {
                    line.render(row, buf);
                }
            }
            Status::Finished(action, report) => {
                let lines = match report {
                    Err(error) => {
                        let label = match action {
                            Action::CheckUpdates => "Update check failed",
                            Action::Update => "Installation failed",
                            Action::Doctor => "Diagnostics failed",
                        };
                        Report {
                            title: Line::from(label.red().bold()),
                            body: word_wrap_lines(error.lines().map(Line::from), width),
                        }
                    }
                    Ok(report) => self.report(*action, report, width),
                };
                self.render_report(lines, body, buf, &mut geo);
            }
        }
    }
}

impl View {
    fn versions(&self, width: usize) -> Vec<Line<'static>> {
        let mut items = vec![format!("TUI {TUI_VERSION}")];
        match &self.snapshot.server {
            Some(s) if s.local => items.push(format!("Local daemon {}", s.version)),
            Some(s) => items.push(format!("Remote server {}", s.version)),
            None => items.push("Managed by host".into()),
        }
        if matches!(self.snapshot.status, Status::Idle)
            && self.snapshot.restart() == Some(Next::RestartTui)
        {
            if let Some(cli) = &self.snapshot.installed_cli {
                items.push(format!("Local CLI on disk {cli}"));
            }
        }
        let joined = items.join(" · ");
        if Line::from(joined.as_str()).width() <= width {
            vec![Line::from(joined.dim())]
        } else {
            word_wrap_lines(items.into_iter().map(|s| Line::from(s.dim())), width)
        }
    }

    fn render_menu(&self, area: Rect, buf: &mut Buffer, geo: &mut Geometry) {
        let mut items = vec![
            (
                "Check for updates",
                "Compare the installed version with the latest release.",
            ),
            (
                row_label(area.width, "Install latest version…", "Install update…"),
                "Update the server executable and keep active tasks running.",
            ),
            (
                row_label(area.width, "Run diagnostics (doctor)", "Run diagnostics"),
                "Check configuration, providers, storage and system support.",
            ),
        ];
        match self.snapshot.restart() {
            Some(Next::RestartTui) => items.push((
                "Restart TUI…",
                "Reopen the main conversation in the updated TUI.",
            )),
            Some(Next::RestartDaemon(_)) => items.push((
                "Restart local daemon…",
                "Review how to switch the daemon to this CLI version.",
            )),
            _ => {}
        }
        let width = usize::from(area.width);
        let label_width = items
            .iter()
            .map(|(s, _)| Line::from(*s).width())
            .max()
            .unwrap_or_default();
        let wide = items
            .iter()
            .all(|(_, s)| label_width + 4 + s.len() <= width);
        let shown = usize::from(area.height).min(items.len());
        let start = (self.selected + 1).saturating_sub(shown);
        let mut rows = area.rows();
        for ((index, (label, description)), row) in
            items.iter().enumerate().skip(start).zip(&mut rows)
        {
            let selected = self.selected == index;
            let marker = if selected { "› " } else { "  " };
            let text = truncate_to_width(label, width.saturating_sub(2));
            let label = Span::raw(format!("{marker}{text}"));
            let mut line = Line::from(if selected {
                label.fg(accent_color()).bold()
            } else {
                label
            });
            if wide {
                line.push_span(" ".repeat(label_width + 4 - line.width()));
                line.push_span(description.dim());
            }
            line.render(row, buf);
            geo.hits.push((row, index));
        }
        if !wide {
            let detail = items[self.selected].1;
            let lines = word_wrap_lines([Line::from(detail.dim())], width);
            if usize::from(area.height) > shown + lines.len() {
                rows.next();
            }
            for (line, row) in lines.into_iter().zip(rows) {
                line.render(row, buf);
            }
        }
    }

    fn render_confirmation(&self, action: Next, area: Rect, buf: &mut Buffer, geo: &mut Geometry) {
        let (question, detail, summary) = match action {
            Next::RestartTui => (
                format!("Restart TUI with {}?", self.snapshot.installed_cli.as_deref().unwrap_or_default()),
                "Unsaved drafts will be lost. The main conversation will reopen. Keep the daemon running or restart it separately.",
                "Lose unsaved drafts?",
            ),
            Next::RestartDaemon(DaemonRestart::Graceful) => (
                format!("Local daemon {} → {TUI_VERSION}", self.snapshot.server.as_ref().map(|s| s.version.as_str()).unwrap_or_default()),
                WAIT_FOR_WORK,
                "Restart local daemon?",
            ),
            Next::RestartDaemon(DaemonRestart::Force) => (
                "Force restart the local daemon?".into(),
                FORCE_WARNING,
                "Stop all clients’ work?",
            ),
            Next::Install if self.snapshot.local() => (
                "Install the latest version locally?".into(),
                "This updates the local daemon's executable. Running tasks and the current TUI stay connected.",
                "Install locally?",
            ),
            Next::Install => (
                "Install the latest version on the server?".into(),
                "Only the server installation changes. Restart it on the server host.",
                "Update remote server?",
            ),
        };
        let choices = self.choices(action);
        let width = usize::from(area.width);
        let height = usize::from(area.height);
        let mut lines = word_wrap_lines(
            [Line::from(question).bold(), Line::from(detail.dim())],
            width,
        );
        let space = height.saturating_sub(choices.len());
        if space < lines.len() {
            lines = word_wrap_lines([Line::from(summary).bold()], width);
        }
        if space > lines.len() {
            lines.push(Line::default());
        }
        let mut rows = area.rows();
        for (line, row) in lines.iter().take(space).zip(&mut rows) {
            line.render(row, buf);
        }
        let start = (self.choice + 1).saturating_sub(height);
        for ((index, label), row) in choices.iter().enumerate().skip(start).zip(rows) {
            let label = if space == 0 && action == Next::RestartTui && index == 1 {
                "Lose drafts & restart"
            } else {
                label
            };
            let line = if self.choice == index {
                Line::from(format!("› {label}")).fg(accent_color()).bold()
            } else {
                Line::from(format!("  {label}"))
            };
            line.render(row, buf);
            geo.hits.push((row, index));
        }
    }

    fn report(&self, action: Action, report: &MaintenanceReport, width: usize) -> Report {
        if !report.checks.is_empty() {
            return diagnostics(&report.checks, width);
        }
        if let Some(update) = &report.update {
            return self.update_report(action, report, update, width);
        }
        // Older servers return a plain-text report only.
        let title = if report.code == 0 {
            Line::from("Completed".green().bold())
        } else {
            Line::from(
                format!("Needs attention · exit {}", report.code)
                    .yellow()
                    .bold(),
            )
        };
        Report {
            title,
            body: word_wrap_lines(report.output.lines().map(Line::from), width),
        }
    }

    fn update_report(
        &self,
        action: Action,
        report: &MaintenanceReport,
        update: &UpdateDetails,
        width: usize,
    ) -> Report {
        let installed = update.installed_version.as_deref();
        let pending = installed
            .zip(self.snapshot.server.as_ref())
            .is_some_and(|(disk, server)| newer(disk, &server.version));
        let latest = &update.latest_version;
        let title = if report.code != 0 {
            "Manual update required".yellow().bold()
        } else if report.notice.is_some() {
            format!("Update available · {latest}")
                .fg(accent_color())
                .bold()
        } else if pending {
            "Update installed · restart pending".green().bold()
        } else if installed.is_some_and(|v| newer(v, latest)) {
            "Installed build is newer than the latest release"
                .green()
                .bold()
        } else {
            "No update needed".green().bold()
        };
        let mut lines = Vec::<Line>::new();
        if pending {
            let next = match self.snapshot.restart() {
                Some(Next::RestartTui) => "Restart the TUI, then choose when to restart the local daemon.",
                Some(Next::RestartDaemon(_)) => "Restart the local daemon to use the updated CLI.",
                _ if self.snapshot.local() => "Reopen the installed CLI to switch the local daemon to it.",
                _ => "Restart the service on the server host, then reconnect. Your local TUI is unchanged.",
            };
            lines.push(next.into());
        }
        if report.code != 0 || report.notice.is_some() {
            if let Some(instruction) = &update.manual {
                lines.push(instruction.clone().into());
            }
        } else if action == Action::Update && installed.is_none() {
            lines.push(report.output.clone().into());
        }
        let mut lines = word_wrap_lines(lines, width);
        lines.push(Line::default());
        if let Some(version) = installed {
            lines.extend(field("Installed", version, width));
        }
        lines.extend(field("Latest", latest, width));
        lines.extend(field("Source", &update.installation, width));
        lines.extend(field("Executable", &update.executable, width));
        lines.extend(field("Notes", &update.release_notes, width));
        Report {
            title: title.into(),
            body: lines,
        }
    }

    fn render_report(&self, report: Report, area: Rect, buf: &mut Buffer, geo: &mut Geometry) {
        let mut rows = area.rows();
        let mut capacity = usize::from(area.height);
        let title = word_wrap_lines([report.title], usize::from(area.width));
        let follow_up = self.snapshot.follow_up();
        let mut lines = report.body;
        if capacity > title.len() + usize::from(follow_up.is_some()) {
            capacity -= title.len();
            for (line, row) in title.into_iter().zip(&mut rows) {
                line.render(row, buf);
            }
        } else {
            lines.splice(..0, title);
        }
        if let Some(next) = follow_up.filter(|_| capacity > 1) {
            let label = match next {
                Next::RestartTui => "Restart TUI…",
                Next::RestartDaemon(_) => "Restart local daemon…",
                Next::Install => {
                    row_label(area.width, "Install latest version…", "Install update…")
                }
            };
            let row = rows.next().unwrap();
            Line::from(format!("› {label}"))
                .bold()
                .fg(accent_color())
                .render(row, buf);
            geo.hits.push((row, 0));
            capacity -= 1;
        }
        if lines.len() > capacity && lines.first().is_some_and(|line| line.width() == 0) {
            lines.remove(0);
        }
        geo.max = lines.len().saturating_sub(capacity);
        geo.offset = geo.offset.min(geo.max);
        geo.page_height = capacity;
        for (line, row) in lines.iter().skip(geo.offset).zip(rows) {
            line.render(row, buf);
        }
    }
}

fn row_label(width: u16, full: &'static str, compact: &'static str) -> &'static str {
    if Line::from(full).width() + 2 <= usize::from(width) {
        full
    } else {
        compact
    }
}

fn field(label: &str, value: &str, width: usize) -> Vec<Line<'static>> {
    let prefix = Line::from(format!("{label:<12}").dim());
    value_rows(prefix, value, width)
}

fn value_rows(prefix: Line<'static>, value: &str, width: usize) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    let prefix = if prefix.width() >= width
        || (width < 54 && prefix.width() + Line::from(value).width() > width)
    {
        rows.extend(word_wrap_lines([prefix], width));
        Line::from(" ".repeat(2.min(width.saturating_sub(1))))
    } else {
        prefix
    };
    let indent = " ".repeat(prefix.width());
    let options = RtOptions::new(width)
        .initial_indent(prefix)
        .subsequent_indent(indent.into());
    rows.extend(word_wrap_lines(value.split('\n').map(Line::from), options));
    rows
}

fn diagnostics(checks: &[DiagnosticCheck], width: usize) -> Report {
    let count = |status| checks.iter().filter(|c| c.status == status).count();
    let failed = count(CheckStatus::Failed);
    let title = Line::from(vec![
        format!("{} passed", count(CheckStatus::Passed))
            .green()
            .bold(),
        " · ".dim(),
        if failed == 0 {
            "0 failed".into()
        } else {
            format!("{failed} failed").red().bold()
        },
        " · ".dim(),
        format!("{} skipped", count(CheckStatus::Skipped)).dim(),
    ]);
    let mut lines = vec![Line::default()];
    for check in checks {
        let icon = match check.status {
            CheckStatus::Passed => "✓ ".green(),
            CheckStatus::Failed => "× ".red(),
            CheckStatus::Skipped => "– ".dim(),
            CheckStatus::Unknown => "? ".dim(),
        };
        let mut line = Line::from(vec![icon, check.name.clone().bold()]);
        line.push_span(" ".repeat(14usize.saturating_sub(line.width()).max(1)));
        lines.extend(value_rows(line, &check.detail, width));
    }
    Report { title, body: lines }
}

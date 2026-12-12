use super::App;
use crate::history_cell::PlainHistoryCell;
use crate::TuiMaintenanceAction;
use ratatui::text::Line;

impl App {
    pub(crate) fn show_server_version(&mut self) {
        if let Some((server, local, pid)) = self.bridge.server_version() {
            self.chat_widget.show_server_version(
                &server,
                local,
                pid,
                self.bridge
                    .restart_local_daemon
                    .as_ref()
                    .is_some_and(|restart| restart.allow_force),
            );
        }
    }

    pub(super) fn run_maintenance(&mut self, action: TuiMaintenanceAction) {
        let lines = match self.bridge.maintenance(action) {
            Ok(report) => {
                if let Some(notice) = report.notice {
                    self.apply_appearance(crate::appearance::AppearanceEvent::UpdateNotice(notice));
                }
                let mut lines: Vec<_> = report
                    .output
                    .lines()
                    .map(|s| Line::from(s.to_owned()))
                    .collect();
                lines.push(format!("Exit code {}", report.code).into());
                lines
            }
            Err(error) => vec![error.into()],
        };
        self.chat_widget
            .open_result("maintenance", Box::new(PlainHistoryCell::new(lines)));
        self.schedule_frame(std::time::Instant::now());
    }
}

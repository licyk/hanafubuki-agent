use super::App;
use crate::history_cell::PlainHistoryCell;
use crate::TuiMaintenanceAction;
use ratatui::text::Line;

impl App {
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

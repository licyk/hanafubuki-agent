//! The work belongs to the connection. Closing Settings hides the page without
//! cancelling an installation or losing the result before the user returns.

use std::io::{self, Write};
use std::time::Instant;

use ratatui::backend::Backend;

use super::App;
use crate::appearance::AppearanceEvent;
use crate::commands::maintenance::{Event, Next, Snapshot, Status, MAINTENANCE};
use crate::tui::Tui;
use crate::TuiMaintenanceAction as Action;

#[derive(Default)]
pub(crate) struct Maintenance {
    pub(crate) local_cli_version: Option<crate::TuiLocalCliVersion>,
    pub(crate) snapshot: Snapshot,
    pub(super) checked_locally: bool,
    pub(crate) restart_tui: bool,
}

impl App {
    pub(crate) fn show_server_version(&mut self) {
        if let Some(server) = self.bridge.server_version() {
            self.chat_widget.show_server_version(
                &server.version,
                server.local,
                server.restart_pid,
                server.allow_force,
            );
        }
    }

    pub(super) fn handle_maintenance<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        event: Event,
    ) -> bool {
        let snapshot = &mut self.maintenance.snapshot;
        match event {
            // Retain the identity shown at confirmation. The daemon launcher
            // checks that PID before stopping the serving instance.
            Event::Open => snapshot.server = self.bridge.server_version(),
            Event::Finished(action, report, cli) => {
                let local_update = snapshot.local() && action != Action::Doctor;
                if local_update && report.as_ref().is_ok_and(|report| report.code == 0) {
                    self.maintenance.checked_locally = true;
                    snapshot.installed_cli = cli;
                    let notice = report
                        .as_ref()
                        .ok()
                        .and_then(|report| report.notice.clone());
                    self.apply_appearance(AppearanceEvent::UpdateNotice(notice));
                }
                self.maintenance.snapshot.status = Status::Finished(action, report);
            }
            _ if matches!(snapshot.status, Status::Running(..)) => return true,
            Event::Run(action) => {
                snapshot.status = Status::Running(action, Instant::now());
                let probe = if snapshot.local() && action != Action::Doctor {
                    self.maintenance.local_cli_version.clone()
                } else {
                    None
                };
                self.bridge.maintenance(action, probe);
            }
            Event::Dismiss => snapshot.status = Status::Idle,
            Event::RestartTui if snapshot.restart() == Some(Next::RestartTui) => {
                self.chat_widget.close_settings_page(MAINTENANCE.name);
                self.close_settings_center(tui);
                self.maintenance.restart_tui = true;
                return false;
            }
            Event::RestartDaemon(mode) => {
                let Some(pid) = snapshot.server.as_ref().and_then(|s| s.restart_pid) else {
                    return true;
                };
                self.chat_widget.close_settings_page(MAINTENANCE.name);
                self.close_settings_center(tui);
                self.bridge.restart_daemon(pid, mode);
                return true;
            }
            Event::RestartTui => return true,
        }
        self.chat_widget
            .maintenance_snapshot(self.maintenance.snapshot.clone());
        self.schedule_frame(Instant::now());
        true
    }
}

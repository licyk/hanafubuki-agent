// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! As with the external editor, a host operation temporarily owns the terminal.
use super::App;
use crate::tui::Tui;
use crate::TuiMaintenanceAction;
use ratatui::backend::Backend;
use std::io::{self, Write};

impl App {
    pub(super) fn run_maintenance<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        action: TuiMaintenanceAction,
    ) {
        let released = tui.release();
        let result = self.bridge.maintenance(action).and_then(|report| {
            println!("{}", report.output);
            if let Some(notice) = report.notice {
                self.apply_appearance(crate::appearance::AppearanceEvent::UpdateNotice(notice));
            }
            if report.code == 0 {
                Ok(())
            } else {
                Err(format!(
                    "Server maintenance exited with code {}",
                    report.code
                ))
            }
        });
        if let Err(e) = &result {
            eprintln!("{e}");
        }
        println!("\nPress Enter to return to the Agent.");
        let mut line = String::new();
        let _ = io::stdin().read_line(&mut line);
        let reclaimed = tui.reclaim(released);
        if let Err(error) = result {
            self.chat_widget.add_error_message(error);
        }
        if let Err(error) = reclaimed {
            self.chat_widget.add_error_message(error.to_string());
        }
        self.schedule_frame(std::time::Instant::now());
    }
}

// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).
// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use super::*;

impl App {
    pub(super) fn alt_screen_open(&self) -> bool {
        self.overlay.is_some()
            || self.resume_picker.is_some()
            || self.workspace.agents_open()
            || self.workspace.settings_open()
            || self.workspace.sidebar.uses_fullscreen()
            || self.workspace.closing_pane.is_some()
    }

    pub(super) fn open_overlay<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        overlay: Overlay,
    ) {
        // The transcript view reads the pointer; the pager leaves the
        // wheel to the terminal, which turns it into arrow keys.
        self.enter_alt_screen(tui, true);
        self.workspace.sidebar.cancel_pointer();
        self.overlay = Some(overlay);
        self.schedule_frame(Instant::now());
    }

    /// The alternate screen for an overlay: entered in terminal mode,
    /// already held in owned mode, where only the pointer changes hands.
    pub(super) fn enter_alt_screen<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        capture_mouse: bool,
    ) {
        self.cancel_workspace_gesture();
        self.chat_widget.clear_composer_prediction();
        if self.alt_screen_open() {
            return;
        }
        if self.mode.is_owned() {
            let _ = tui.set_mouse_capture(capture_mouse);
        } else {
            let _ = tui.enter_alt_screen(capture_mouse);
        }
    }

    /// Opens the resume picker; `at_startup` when the interface was asked
    /// to resume, before it showed any session.
    pub(crate) fn open_resume_picker<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        at_startup: bool,
    ) {
        let picker = self.bridge.picker(at_startup);
        self.show_resume_picker(tui, picker);
    }

    pub(super) fn show_resume_picker<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        picker: ResumePicker,
    ) {
        self.enter_alt_screen(tui, true);
        self.resume_picker = Some(picker);
        self.load_picker_pages();
        self.schedule_frame(Instant::now());
    }

    pub(super) fn load_picker_pages(&mut self) {
        if let Some((token, request)) = self
            .resume_picker
            .as_mut()
            .and_then(ResumePicker::next_request)
        {
            self.bridge.load_picker(token, request);
        }
    }

    /// The last overlay closed: in terminal mode, the terminal's own screen
    /// again, with what was committed meanwhile written into its
    /// scrollback; in owned mode, the transcript view takes the pointer
    /// back.
    pub(super) fn leave_alt_screen<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) {
        self.cancel_workspace_gesture();
        if self.alt_screen_open() {
            return;
        }
        if self.mode.is_owned() {
            let _ = tui.set_mouse_capture(true);
        } else {
            let _ = tui.leave_alt_screen();
            tui.insert_history_lines(std::mem::take(&mut self.deferred_history_lines));
        }
        self.schedule_frame(Instant::now());
    }

    /// Draws the open overlay.
    pub(super) fn draw_overlay<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) -> io::Result<()> {
        let Some(overlay) = self.overlay.as_mut() else {
            return Ok(());
        };
        let mut ticking = false;
        let start = Instant::now();
        let mut sliding = false;
        if let Overlay::Trajectory(view) = overlay {
            let size = tui.terminal.size()?;
            let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
            sliding = view.prepare_frame(area, start, tui.terminal.previous_buffer());
        }
        if let Overlay::Transcript(transcript) = overlay {
            let width = tui.terminal.size()?.width;
            transcript.set_browsing(self.backtrack.is_browsing());
            ticking = transcript.tick(width);
        }
        tui.draw(u16::MAX, |frame| {
            let area = frame.area();
            if let Some(position) = overlay.render(area, frame.buffer_mut()) {
                frame.set_cursor_position(position);
            }
            if let Overlay::Transcript(transcript) = overlay {
                transcript.collect_hover_targets(&mut frame.hover_targets);
            } else if let Overlay::Static(view) = overlay {
                view.hover_targets(&mut frame.hover_targets);
            } else if let Overlay::Trajectory(view) = overlay {
                view.hover_targets(&mut frame.hover_targets);
                frame.sidebar_image = view.placement.take();
            }
            if let Some(notice) = &self.copy_notice {
                // The trajectory's header follows its tab strip.
                let row = if matches!(overlay, Overlay::Trajectory(_)) && area.height > 3 {
                    ratatui::layout::Rect {
                        y: area.y + 1,
                        height: 1,
                        ..area
                    }
                } else {
                    area
                };
                notice.paint(row, frame.buffer_mut());
            }
        })?;
        if matches!(overlay, Overlay::Transcript(view) if view.needs_animation())
            || matches!(overlay, Overlay::Trajectory(view) if view.needs_animation())
        {
            self.schedule_frame(start + crate::shimmer::live_interval());
        }
        if sliding {
            self.schedule_frame(start + crate::motion::SLIDE_FRAME);
        }
        if ticking {
            self.schedule_frame(Instant::now() + VIEW_TICK);
        }
        Ok(())
    }
}

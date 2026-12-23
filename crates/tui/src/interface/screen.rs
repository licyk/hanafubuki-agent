//! A single terminal owner from the first keystroke through shutdown.
use super::line::Line;
use super::{Change, TuiEvents, TuiExit, TuiOptions, TuiResume, TuiStartup};
use crate::agent_bridge::Prepared;
use crate::app::InputReceiver;
use crate::app_event::AppEvent;
use crate::bottom_pane::{BottomPaneView, StartupDraft};
use crate::cwd_prompt::{CwdChoice, CwdPrompt};
use crate::daemon_prompt::{DaemonRestart, Decision, Recovery};
use crate::keymap;
use crate::render::renderable::Renderable;
use crate::transcript_mode::TranscriptMode;
use crate::tui::{self, InputReader, Tui};
use hanafubuki_agent_foundation::startup_timings;
use hanafubuki_agent_settings_types::{AgentAlternateScreen, AgentResumeCwd};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use std::io;
use tokio::sync::oneshot;

enum Prompt {
    Daemon(Box<Recovery>, oneshot::Sender<Option<DaemonRestart>>),
    Directory(CwdPrompt, oneshot::Sender<AgentResumeCwd>),
}

pub(super) struct Screen {
    line: Line,
    stage: &'static str,
    viewport: Option<(TranscriptMode, Tui)>,
    input: Option<InputReader>,
    draft: Option<StartupDraft>,
    queued: Vec<AppEvent>,
    prompt: Option<Prompt>,
    focused: bool,
    allow_send: bool,
    restore: Option<tui::RestoreOnDrop>,
}

fn terminal_error(stage: &str, e: io::Error) -> String {
    format!("the terminal ({stage}): {e}")
}

impl Screen {
    pub(super) fn new(ui: &TuiStartup, options: &TuiOptions) -> Result<Self, String> {
        startup_timings::mark("terminal");
        let restore = tui::init().map_err(|e| terminal_error("init", e))?;
        let input =
            InputReader::start(ui.sender.clone()).map_err(|e| terminal_error("input", e))?;
        let stage = match options.resume {
            Some(TuiResume::Picker) => "Loading sessions",
            Some(_) => "Resuming session",
            None if options.endpoint.is_some() => "Connecting to the server",
            None if options.local_daemon.is_some() => "Starting local daemon",
            _ => "Preparing workspace",
        };
        let mut screen = Self {
            line: Line::default(),
            stage,
            viewport: None,
            input: Some(input),
            draft: Some(StartupDraft::new(ui.sender.clone())),
            queued: Vec::new(),
            prompt: None,
            focused: false,
            allow_send: options.prompt.is_none() && options.resume.is_none(),
            restore: Some(restore),
        };
        screen
            .draw()
            .map_err(|e| terminal_error("startup draw", e))?;
        startup_timings::mark("editor_ready");
        Ok(screen)
    }

    pub(super) fn wait(&mut self, ui: &TuiStartup, events: &InputReceiver) -> Result<bool, String> {
        let mut finished = 0;
        loop {
            // The startup screen reads the same two queues as the app loop,
            // and leads with input, so a key typed before the handoff is
            // handled here instead of waiting in the input queue.
            let event = match events.recv_timeout(crate::app::IDLE_WAIT) {
                Ok(event) => event,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("the terminal input was closed".to_owned())
                }
            };
            let draft = self.draft.as_mut().expect("startup draft");
            let event = match event {
                AppEvent::Mouse(mouse) if self.focused && self.prompt.is_none() => {
                    if let Some((_, tui)) = &mut self.viewport {
                        tui.observe_hover(mouse);
                    }
                    draft
                        .mouse_key(mouse)
                        .map_or(AppEvent::Mouse(mouse), |key| {
                            AppEvent::Key(key, std::time::Instant::now())
                        })
                }
                other => {
                    if !matches!(other, AppEvent::Redraw) {
                        draft.cancel_press();
                    }
                    other
                }
            };
            // Request focus only after drawing a *new* target. A directory
            // question can arrive while the draft's focus event is in flight.
            let request_focus = self.focused
                || matches!(&event, AppEvent::Startup(change)
                if matches!(**change, Change::Preferences { .. } | Change::Directory(..) | Change::Daemon(..)));
            match event {
                AppEvent::Startup(change) => match *change {
                    Change::Finished => {
                        finished += 1;
                        if finished == 2 {
                            // Drain keys already queued by the probes before a setup or
                            // version choice can acquire focus.
                            ui.send(Change::Handoff);
                        }
                        continue;
                    }
                    Change::HostFailed => return Ok(false),
                    Change::Handoff => return Ok(true),
                    Change::Focus(prompt) => {
                        self.focused = self.prompt.is_some() == prompt;
                        continue;
                    }
                    Change::Stage(stage) => self.stage = stage,
                    Change::Preferences {
                        screen,
                        keys,
                        can_submit,
                        disable_paste_burst,
                        vim,
                    } => {
                        self.open(ui, Some(screen))
                            .map_err(|e| terminal_error("open", e))?;
                        keymap::install(keys);
                        self.draft
                            .as_mut()
                            .expect("startup draft")
                            .configure_editing(disable_paste_burst, vim);
                        self.allow_send &= can_submit;
                    }
                    Change::Daemon(version, protocol, pid, send) => {
                        self.open(ui, None).map_err(|e| terminal_error("open", e))?;
                        self.prompt = Some(Prompt::Daemon(
                            Box::new(Recovery::new(version, protocol, pid)),
                            send,
                        ));
                        self.focused = false;
                    }
                    Change::Directory(current, saved, send) => {
                        self.prompt = Some(Prompt::Directory(CwdPrompt::new(current, saved), send));
                        self.focused = false;
                    }
                },
                AppEvent::Key(k, _) if keymap::ignore_key(&k) => continue,
                AppEvent::Key(k, _)
                    if k.modifiers.contains(KeyModifiers::CONTROL)
                        && (k.code == KeyCode::Char('c')
                            || (k.code == KeyCode::Char('d')
                                && self.draft.as_ref().is_none_or(|d| d.text().0.is_empty()))) =>
                {
                    return Ok(false)
                }
                AppEvent::Key(..) | AppEvent::Paste(_) | AppEvent::Mouse(_) => {
                    self.input(event).map_err(|e| terminal_error("input", e))?;
                }
                AppEvent::Redraw => {}
                other => {
                    self.queued.push(other);
                    continue;
                }
            }
            self.draw().map_err(|e| terminal_error("draw", e))?;
            if request_focus && !self.focused && self.viewport.is_some() {
                ui.send(Change::Focus(self.prompt.is_some()));
            }
        }
    }

    fn open(&mut self, ui: &TuiStartup, screen: Option<AgentAlternateScreen>) -> io::Result<()> {
        self.line.clear()?;
        let input = self.input.as_mut().expect("startup owns the reader");
        startup_timings::mark("viewport");
        let mut paused = false;
        let mode = match screen {
            Some(setting) => TranscriptMode::resolve(setting, || {
                crate::terminal_detection::probe_apple_terminal_over_ssh(&ui.sender, || {
                    input.pause();
                    paused = true;
                })
                .unwrap_or(false)
            }),
            None => TranscriptMode::Terminal,
        };
        // The Windows console reads its cursor position without reading stdin.
        if cfg!(unix) && !mode.is_owned() && !paused {
            input.pause();
            paused = true;
        }
        let mut tui = Tui::new(tui::terminal(mode.is_owned())?);
        if paused {
            input.spawn()?;
        }
        if mode.is_owned() {
            tui.enter_alt_screen(true)?;
        } else if screen.is_none() {
            tui.set_inline_mouse_capture(true)?;
        }
        self.viewport = Some((mode, tui));
        startup_timings::mark("viewport_ready");
        self.focused = false;
        Ok(())
    }

    fn input(&mut self, event: AppEvent) -> io::Result<()> {
        let draft = self.draft.as_mut().expect("startup draft");
        if !self.focused || self.prompt.is_none() {
            match event {
                AppEvent::Key(key, at) => draft.key(key, self.focused && self.allow_send, at),
                AppEvent::Paste(text) => draft.paste(text),
                _ => {}
            }
            return Ok(());
        }
        if let (Some((_, tui)), AppEvent::Mouse(mouse)) = (&mut self.viewport, &event) {
            tui.observe_hover(*mouse);
        }
        match self.prompt.take().expect("active choice") {
            Prompt::Directory(mut prompt, send) => {
                let key = match event {
                    AppEvent::Key(key, _) => Some(key),
                    AppEvent::Mouse(mouse) => prompt.mouse_key(mouse),
                    _ => None,
                };
                if let Some(choice) = key.and_then(|key| prompt.handle_key(key)) {
                    let _ = send.send(match choice {
                        Some(CwdChoice::Session) => AgentResumeCwd::Session,
                        _ => AgentResumeCwd::Current,
                    });
                    return Ok(());
                }
                self.prompt = Some(Prompt::Directory(prompt, send));
            }
            Prompt::Daemon(mut prompt, send) => {
                match prompt.input(event) {
                    Decision::Done(mode) => {
                        self.leave_viewport()?;
                        let _ = send.send(mode);
                        return Ok(());
                    }
                    Decision::Refocus => self.focused = false,
                    Decision::Waiting => {}
                }
                self.prompt = Some(Prompt::Daemon(prompt, send));
            }
        }
        Ok(())
    }

    fn draw(&mut self) -> io::Result<()> {
        let draft = self.draft.as_mut().expect("startup draft");
        let Some((mode, tui)) = self.viewport.as_mut() else {
            let (text, cursor) = draft.text();
            return self.line.draw(self.stage, (&text, cursor));
        };
        if let Some(prompt) = &self.prompt {
            return tui.draw(u16::MAX, |frame| {
                let area = frame.area();
                match prompt {
                    Prompt::Daemon(prompt, _) => {
                        prompt.view.render(area, frame.buffer_mut());
                        prompt.view.hover_targets(&mut frame.hover_targets);
                    }
                    Prompt::Directory(prompt, _) => {
                        prompt.render(area, frame.buffer, &mut frame.hover_targets)
                    }
                }
            });
        }
        let title = if draft.waiting() {
            "Waiting to send".to_owned()
        } else {
            format!("{}…", self.stage)
        };
        let width = tui.terminal.size().map(|size| size.width).unwrap_or(80);
        let editor = draft.editor(self.allow_send, width);
        let height = editor.desired_height(width).saturating_add(1);
        tui.draw(if mode.is_owned() { u16::MAX } else { height }, |frame| {
            let mut area = frame.area();
            area.y = area.bottom().saturating_sub(height).max(area.y);
            area.height = height.min(area.height);
            ratatui::widgets::Widget::render(
                ratatui::text::Line::from(title),
                area,
                frame.buffer_mut(),
            );
            area.y = area.y.saturating_add(1);
            area.height = area.height.saturating_sub(1);
            editor.render(area, frame.buffer_mut());
            if let Some(cursor) = editor.cursor_pos(area) {
                frame.set_cursor_position(cursor);
                frame.insert_cursor = editor.insert_cursor();
            }
            editor.hover_targets(&mut frame.hover_targets);
        })
    }

    pub(super) fn run(
        &mut self,
        events: &mut TuiEvents,
        options: TuiOptions,
        prepared: Prepared,
    ) -> Result<TuiExit, String> {
        let (mode, tui) = self
            .viewport
            .as_mut()
            .ok_or("terminal preferences missing")?;
        tui.set_input(self.input.take().expect("reader moves to the app once"));
        let draft = self.draft.take().expect("draft moves to the app once");
        let result = super::run_app(
            events,
            options,
            prepared,
            *mode,
            tui,
            draft,
            std::mem::take(&mut self.queued),
        );
        let left = self
            .leave_viewport()
            .map_err(|e| terminal_error("leave", e));
        let exit = result?;
        left?;
        Ok(exit)
    }

    fn leave_viewport(&mut self) -> io::Result<()> {
        if let Some((mode, mut tui)) = self.viewport.take() {
            tui.stop_input();
            if mode.is_owned() {
                let _ = tui.leave_alt_screen();
            } else {
                tui.set_inline_mouse_capture(false)?;
            }
            tui.leave()?;
        }
        self.focused = false;
        Ok(())
    }

    pub(super) fn close(&mut self) {
        self.input.take();
        let _ = self.leave_viewport();
        let _ = self.line.clear();
        self.restore.take();
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.close();
    }
}

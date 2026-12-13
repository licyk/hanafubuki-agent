//! One reader per open output page. Dropping a pending request cancels both
//! the idle timer and the wait on the connection's response channel.

mod text;

use hanafubuki_agent_client_types::{AgentBackgroundTerminal, AgentTerminalTarget};
use hanafubuki_agent_execution::AgentExecutionOutput;
use ratatui::crossterm::event::KeyCode;
use tokio::sync::oneshot;
use uuid::Uuid;

use super::{input::scroll_text, TaskAction, Tasks};
use text::OutputText;

#[derive(Debug)]
pub(crate) struct OutputRead {
    pub(crate) id: Uuid,
    pub(crate) target: AgentTerminalTarget,
    pub(crate) offset: u64,
    pub(crate) idle: bool,
    pub(crate) cancelled: oneshot::Receiver<()>,
}

pub(super) enum State {
    Loading,
    Live,
    Ended(Option<i32>),
    Released,
    Failed(String),
}

pub(super) struct Output {
    pub(super) target: AgentTerminalTarget,
    pub(super) command: String,
    pub(super) started: u128,
    pub(super) state: State,
    pub(super) text: OutputText,
    offset: u64,
    pending: Option<(Uuid, oneshot::Sender<()>)>,
}

impl Output {
    fn new(row: &AgentBackgroundTerminal) -> Self {
        Self {
            target: row.target(),
            command: row.terminal.command.clone(),
            started: row.terminal.created_at_ms,
            state: State::Loading,
            text: OutputText::default(),
            offset: 0,
            pending: None,
        }
    }

    fn read(&mut self, idle: bool) -> OutputRead {
        let (cancel, cancelled) = oneshot::channel();
        let id = Uuid::new_v4();
        self.pending = Some((id, cancel));
        OutputRead {
            id,
            target: self.target,
            offset: self.offset,
            idle,
            cancelled,
        }
    }

    pub(super) fn active(&self) -> bool {
        matches!(self.state, State::Loading | State::Live)
    }
}

impl Tasks {
    pub(super) fn open_output(&mut self) -> Option<TaskAction> {
        let row = self.view.as_ref()?.tasks.terminals.get(self.selected())?;
        let mut output = Output::new(row);
        let read = output.read(false);
        self.output = Some(output);
        self.screen.hits.clear();
        Some(TaskAction::ReadOutput(read))
    }

    pub(crate) fn output_page(
        &mut self,
        id: Uuid,
        result: Result<Option<AgentExecutionOutput>, String>,
    ) -> Option<OutputRead> {
        let output = self.output.as_mut()?;
        if output.pending.as_ref()?.0 != id {
            return None;
        }
        output.pending = None;
        match result {
            Ok(Some(page)) => {
                let empty = page.chunks.is_empty();
                output.text.push(&page, output.offset);
                output.offset = page.next_offset;
                if page.status.is_terminal() {
                    output.state = State::Ended(page.exit_code);
                    // The command can have ended with several pages still retained.
                    if empty {
                        return None;
                    }
                } else {
                    output.state = State::Live;
                }
                return Some(output.read(empty));
            }
            Ok(None) if !matches!(output.state, State::Ended(_)) => output.state = State::Released,
            Ok(None) => {}
            Err(error) => output.state = State::Failed(error),
        }
        None
    }

    pub(crate) fn disconnect(&mut self) {
        if let Some(output) = &mut self.output {
            if output.pending.take().is_some() {
                output.state =
                    State::Failed("Connection lost. Reconnect and reopen the terminal.".into());
            }
        }
    }

    pub(super) fn output_key(&mut self, key: KeyCode) {
        match key {
            KeyCode::Esc => {
                self.output = None;
                self.screen.hits.clear();
            }
            KeyCode::Char('x') if self.can_close() => self.confirm_close(false),
            _ => {
                let Some(output) = &mut self.output else {
                    return;
                };
                let height = usize::from(self.screen.details.height).max(1);
                let mut top = output.text.top(height);
                scroll_text(&mut top, key, height, output.text.max_scroll(height));
                output.text.scroll(key, top);
            }
        }
    }
}

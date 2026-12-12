// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).
//! A model's optional questions sit beside the input queue. Each owns its answer
//! draft until the person submits, skips, or the turn finishes.

mod editor;

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use hanafubuki_agent_session_types::AgentAsyncQuestion;

use super::ChatWidget;
use crate::bottom_pane::InlineInput;
use crate::text_formatting::strip_terminal_controls;
use crate::user_message::UserMessage;
use editor::Editor;

const VIEW: &str = "request_user_input_async";

#[derive(Default)]
pub(super) struct Questions(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    seen: HashSet<String>,
    answered: HashSet<String>,
    pending: VecDeque<Pending>,
    index: usize,
    action: Option<QuestionAction>,
    recall: Option<String>,
    esc_back: bool,
    expanded: bool,
}

enum QuestionAction {
    Answer { queue: bool },
    EditQueued,
    Interrupt,
}

struct Pending {
    id: String,
    call_id: String,
    title: String,
    options: Vec<String>,
    selected: usize,
    draft: InlineInput,
    expires: Option<Instant>,
}

impl Pending {
    fn quoted_draft(&self) -> Option<String> {
        let draft = self.draft.text();
        (!draft.trim().is_empty()).then(|| {
            format!(
                "> {}\n\n{}",
                AgentAsyncQuestion::quoted_title(&self.title),
                draft
            )
        })
    }
    fn reply(&self) -> Option<String> {
        let answer = self
            .options
            .get(self.selected)
            .map(String::as_str)
            .unwrap_or_else(|| self.draft.text())
            .trim();
        if answer.is_empty() {
            return None;
        }
        Some(
            hanafubuki_agent_session_types::AgentAsyncQuestionReply::message(
                &self.id,
                &self.title,
                answer,
            ),
        )
    }
}

impl Questions {
    pub(super) fn recalling(&self, id: &str) {
        let mut state = self.0.borrow_mut();
        if state.expanded {
            state.recall = Some(id.into());
        }
    }

    pub(super) fn set_vim_enabled(&self, enabled: bool) {
        for q in &mut self.0.borrow_mut().pending {
            q.draft.set_vim_enabled(enabled);
        }
    }
    pub(super) fn set_esc_back(&self, enabled: bool) {
        self.0.borrow_mut().esc_back = enabled;
    }
    pub(super) fn expanded(&self) -> bool {
        self.0.borrow().expanded
    }
    pub(super) fn summary(&self) -> usize {
        self.0.borrow().pending.len()
    }
    pub(super) fn deadline(&self) -> Option<Instant> {
        let now = Instant::now();
        self.0
            .borrow()
            .pending
            .iter()
            .filter_map(|q| q.expires)
            .filter(|&d| d > now)
            .min()
    }
}

impl ChatWidget {
    pub(super) fn with_question_input<R>(
        &self,
        apply: impl FnOnce(&mut InlineInput) -> R,
    ) -> Option<R> {
        self.bottom_pane.command_view(VIEW)?;
        let mut state = self.async_questions.0.borrow_mut();
        let i = state.index;
        let q = state.pending.get_mut(i)?;
        (q.selected == q.options.len()).then(|| apply(&mut q.draft))
    }

    pub(super) fn finish_question_pastes(&self) {
        for q in &mut self.async_questions.0.borrow_mut().pending {
            if q.draft.paste_pending() {
                q.draft.finish_paste();
            }
        }
    }

    pub(super) fn receive_async_questions(
        &mut self,
        call: String,
        questions: Vec<AgentAsyncQuestion>,
    ) {
        {
            let mut state = self.async_questions.0.borrow_mut();
            if !state.seen.insert(call.clone()) {
                return;
            }
            let expires = (!state.expanded).then(|| Instant::now() + Duration::from_secs(30));
            for (index, question) in questions.into_iter().enumerate() {
                let id = AgentAsyncQuestion::item_id(&call, index);
                if state.answered.contains(&id) || state.answered.contains(&call) {
                    continue;
                }
                state.pending.push_back(Pending {
                    id,
                    call_id: call.clone(),
                    title: strip_terminal_controls(&question.title),
                    options: question
                        .options
                        .unwrap_or_default()
                        .iter()
                        .map(|s| strip_terminal_controls(s))
                        .collect(),
                    selected: 0,
                    draft: InlineInput::new(self.app_event_tx.clone(), self.vim_enabled()),
                    expires,
                });
            }
        }
        self.sync_pending_input();
    }

    pub(super) fn open_async_question(&mut self) -> bool {
        if self.async_questions.summary() == 0 {
            return false;
        }
        let mut state = self.async_questions.0.borrow_mut();
        state.esc_back = self.preferences.question_esc_back;
        state.expanded = true;
        for question in &mut state.pending {
            question.expires = None;
        }
        drop(state);
        self.bottom_pane
            .show_command_view(VIEW, Box::new(Editor::new(self.async_questions.0.clone())));
        true
    }

    pub(super) fn take_async_answer(&mut self) {
        let action = self.async_questions.0.borrow_mut().action.take();
        let queue = match action {
            Some(QuestionAction::EditQueued) => {
                self.edit_queued_message();
                return;
            }
            Some(QuestionAction::Interrupt) => {
                if self.bottom_pane.is_task_running() && !self.interrupt_active_turn() {
                    self.app_event_tx.send(crate::app_event::AppEvent::Op(
                        crate::app_event::Op::Interrupt,
                    ));
                }
                return;
            }
            Some(QuestionAction::Answer { queue }) => queue,
            None => {
                self.sync_pending_input();
                return;
            }
        };
        let reply = {
            let state = self.async_questions.0.borrow();
            state.pending.get(state.index).and_then(Pending::reply)
        };
        if let Some(reply) = reply {
            if self.send_user_message(UserMessage::from_text(reply), queue) {
                let mut state = self.async_questions.0.borrow_mut();
                state.remove_current();
                let empty = state.pending.is_empty();
                drop(state);
                if empty {
                    self.bottom_pane.close_command_views(VIEW);
                }
                self.sync_pending_input();
            }
        }
    }

    pub(super) fn show_edited_input(&mut self, id: Option<&str>, message: UserMessage) {
        let show = {
            let state = self.async_questions.0.borrow();
            state.expanded && (id.is_none() || state.recall.as_deref() == id)
        };
        if show {
            self.bottom_pane.close_command_views(VIEW);
        }
        self.bottom_pane.restore_draft(message);
    }

    pub(super) fn resolve_async_questions(&mut self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let mut state = self.async_questions.0.borrow_mut();
        state.answered.extend(ids.iter().cloned());
        let remains = |q: &Pending| !ids.contains(&q.id) && !ids.contains(&q.call_id);
        let next = state
            .pending
            .iter()
            .take(state.index)
            .filter(|q| remains(q))
            .count();
        let drafts = state
            .pending
            .iter()
            .filter(|q| !remains(q))
            .filter_map(Pending::quoted_draft)
            .collect::<Vec<_>>();
        state.pending.retain(remains);
        state.index = if next < state.pending.len() { next } else { 0 };
        let close = state.expanded && state.pending.is_empty();
        drop(state);
        if close {
            self.bottom_pane.close_command_views(VIEW);
        }
        if !drafts.is_empty() {
            self.bottom_pane
                .append_question_drafts(&drafts.join("\n\n"));
        }
        self.sync_pending_input();
    }

    pub(super) fn reset_async_questions(&mut self) {
        if self.async_questions.expanded() {
            self.bottom_pane.close_command_views(VIEW);
        }
        self.async_questions = Questions::default();
    }

    pub(super) fn finish_async_questions(&mut self) {
        let (pending, expanded) = {
            let mut state = self.async_questions.0.borrow_mut();
            state.index = 0;
            state.action = None;
            (
                std::mem::take(&mut state.pending),
                std::mem::take(&mut state.expanded),
            )
        };
        if pending.is_empty() {
            return;
        }
        if expanded {
            self.bottom_pane.close_command_views(VIEW);
        }
        let drafts: Vec<_> = pending.iter().filter_map(Pending::quoted_draft).collect();
        if !drafts.is_empty() {
            self.bottom_pane
                .append_question_drafts(&drafts.join("\n\n"));
        }
        self.sync_pending_input();
    }
}

impl State {
    fn remove_current(&mut self) {
        self.pending.remove(self.index);
        if self.pending.is_empty() {
            self.expanded = false;
        }
        if self.index >= self.pending.len() {
            self.index = 0;
        }
    }
}

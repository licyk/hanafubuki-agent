// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! What the person sends while the Agent works (Codex's
//! `chatwidget/input_queue.rs` with `input_flow.rs` and
//! `input_restore.rs`): one queue per conversation, which the chat holds
//! with its composer.
//!
//! - **Enter** while a turn runs steers it: the message is sent to the
//!   turn, one at a time so the turn takes them in order, and waits above
//!   the composer until the turn reads it at its next step; only then is it
//!   written into the conversation. Before the turn has started, or while
//!   the last one settles, Enter queues instead; while a review runs, the
//!   message is held for its end.
//! - **Tab** while a turn runs queues the message; with nothing running it
//!   sends it, as Enter does.
//! - **The turn's end** settles the queue once every steer sent has its
//!   answer. Completed or failed: the steers it did not read and the held
//!   messages are sent together as the next turn, else the oldest queued
//!   message is; one turn at a time. Interrupted by Esc with steers
//!   waiting: those steers are sent at once, as one turn, and none goes to
//!   the turn being interrupted, which refuses them. Interrupted
//!   otherwise (Ctrl-C, Esc with no steer waiting): everything waiting goes
//!   back into the composer, before the draft.
//!
//! A steer's message is kept until the turn's `SteeringConsumed` covers its
//! sequence: the Agent drops the steering a cancelled or failed turn had
//! not read, and refuses one that arrives after the turn ended, and the
//! steer's answer can arrive after the turn's end. Messages sent or put
//! back together are one message, a line each, their images renumbered in
//! order (`UserMessage::join`).
//!
//! What was typed can be queued with Tab whatever it is: a message, a `!`
//! shell command or a `/` command. The queue keeps what each one is, so a
//! shell command runs and a command dispatches when the queue reaches it
//! instead of reaching the model as text; anything waiting together is
//! written back one per line, which is also how they are sent back.

use hanafubuki_agent_session_types::AgentTurnAccepted;
use std::collections::VecDeque;

use crate::agent_bridge::SteerOutcome;
use crate::bottom_pane::PendingInput;
use crate::user_message::UserMessage;

#[derive(Default)]
pub(super) struct InputQueue {
    /// A message started a turn that has not started yet (Codex's
    /// `user_turn_pending_start`).
    pending_start: bool,
    /// A review runs: Enter holds the message for its end.
    review: bool,
    /// Sent with Enter during the turn, oldest first, until it reads them.
    steers: Vec<Steer>,
    detached: Vec<(AgentTurnAccepted, Steer)>,
    /// Sent at the end of the turn, together (Codex's rejected steers).
    held: Vec<UserMessage>,
    /// Queued with Tab: each starts a turn of its own.
    queued: VecDeque<UserMessage>,
    /// Esc with steers waiting: once the turn is interrupted, they are
    /// sent at once; until then none is sent to it.
    send_steers_after_interrupt: bool,
    /// The running turn read its steering through this sequence.
    consumed_through: Option<u64>,
    /// The turn (or the review) ended; the queue settles once no steer
    /// waits for its answer.
    ended: Option<Ending>,
    next_id: u64,
    /// Prompts shown already, so another TUI's turn is not shown twice.
    pub(super) shown_prompts: Vec<String>,
    interrupt: Option<Interrupt>,
    command: Option<uuid::Uuid>,
    waiting_for_view: bool,
    steer_hint_drawn: bool,
    just_consumed: bool,
}

struct Interrupt {
    target: AgentTurnAccepted,
    sent: bool,
}

struct Steer {
    id: u64,
    message: UserMessage,
    state: SteerState,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SteerState {
    /// Behind another steer, or not delivered to a turn that ended.
    Waiting,
    /// Sent; its answer has not come.
    Sent,
    /// The turn took it under this sequence.
    Accepted(u64),
}

/// How a turn or a review ended, for the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ending {
    Finished,
    Interrupted,
}

/// What the chat does with a message the person sent.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Submission {
    /// Starts a turn with it.
    Start(UserMessage),
    /// Steers the running turn with it.
    Steer { id: u64, message: UserMessage },
    /// It waits in the queue.
    Waits,
}

/// What the queue asks of the chat once a turn has settled.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Settled {
    /// The next queued item is run: a turn starts with it, a shell command
    /// runs, or a command dispatches.
    Start(UserMessage),
    /// These messages go back into the composer, before the draft.
    Restore(UserMessage),
}

/// What Esc does while a turn runs.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum EscAction {
    Interrupt,
    /// A review would be cancelled with messages held for it: say so
    /// instead (Codex's warning).
    WarnReview,
}

impl InputQueue {
    /// A message sent with Enter; `running` while a turn (or a review)
    /// runs.
    pub(super) fn submit(&mut self, message: UserMessage, running: bool) -> Submission {
        if self.review {
            self.held.push(message);
            return Submission::Waits;
        }
        if running && self.ended.is_none() {
            let id = self.next_id;
            self.next_id += 1;
            self.steers.push(Steer {
                id,
                message,
                state: SteerState::Waiting,
            });
            return match self.next_steer() {
                Some((id, message)) => Submission::Steer { id, message },
                None => Submission::Waits,
            };
        }
        self.queue(message, running)
    }

    /// A message queued with Tab.
    pub(super) fn queue(&mut self, queue: impl Into<UserMessage>, running: bool) -> Submission {
        let queue = queue.into();
        if running
            || self.review
            || self.pending_start
            || self.command.is_some()
            || self.waiting_for_view
            || self.ended.is_some()
            || !self.queued.is_empty()
        {
            self.queued.push_back(queue);
            return Submission::Waits;
        }
        self.pending_start = true;
        Submission::Start(queue)
    }

    /// The steer to send next: the oldest waiting, once none is in flight
    /// and the turn still runs.
    pub(super) fn next_steer(&mut self) -> Option<(u64, UserMessage)> {
        if self.ended.is_some()
            || self.interrupt.is_some()
            || self.send_steers_after_interrupt
            || self
                .steers
                .iter()
                .any(|steer| steer.state == SteerState::Sent)
        {
            return None;
        }
        let steer = self
            .steers
            .iter_mut()
            .find(|steer| steer.state == SteerState::Waiting)?;
        steer.state = SteerState::Sent;
        Some((steer.id, steer.message.clone()))
    }

    /// The answer to steer `id`: its message when the turn has read it
    /// already, to be written into the conversation.
    pub(super) fn steered(&mut self, id: u64, outcome: SteerOutcome) -> Option<UserMessage> {
        if let Some((_, steer)) = self.detached.iter_mut().find(|(_, s)| s.id == id) {
            if let SteerOutcome::Accepted(sequence) = outcome {
                steer.state = SteerState::Accepted(sequence);
            }
            return None;
        }
        let index = self.steers.iter().position(|steer| steer.id == id)?;
        match outcome {
            SteerOutcome::Unknown => Some(self.steers.remove(index).message),
            SteerOutcome::Accepted(sequence)
                if self
                    .consumed_through
                    .is_some_and(|through| sequence <= through) =>
            {
                let message = self.steers.remove(index).message;
                self.note_consumption();
                Some(message)
            }
            SteerOutcome::Accepted(sequence) => {
                self.steers[index].state = SteerState::Accepted(sequence);
                None
            }
            // Once the turn ended, or Esc is interrupting it (which can
            // refuse the steer before its end arrives), it is one of the
            // steers it did not read.
            SteerOutcome::NotDelivered
                if self.ended.is_some() || self.send_steers_after_interrupt =>
            {
                self.steers[index].state = SteerState::Waiting;
                None
            }
            SteerOutcome::NotDelivered => {
                let steer = self.steers.remove(index);
                self.held.push(steer.message);
                None
            }
        }
    }

    /// The turn read its steering through `through`: the steers it read,
    /// oldest first, to be written into the conversation.
    pub(super) fn consumed(&mut self, through: u64) -> Vec<UserMessage> {
        self.consumed_through = Some(self.consumed_through.map_or(through, |t| t.max(through)));
        let (read, waiting): (Vec<Steer>, Vec<Steer>) = std::mem::take(&mut self.steers)
            .into_iter()
            .partition(|steer| matches!(steer.state, SteerState::Accepted(s) if s <= through));
        self.steers = waiting;
        if !read.is_empty() {
            self.note_consumption();
        }
        read.into_iter().map(|steer| steer.message).collect()
    }

    pub(super) fn turn_started(&mut self) {
        self.pending_start = false;
        self.ended = None;
        self.steer_hint_drawn = false;
        self.just_consumed = false;
        self.consumed_through = None;
    }

    pub(super) fn turn_ended(&mut self, ending: Ending) {
        self.pending_start = false;
        self.ended = Some(ending);
    }

    pub(super) fn in_review(&self) -> bool {
        self.review
    }

    pub(super) fn queues_on_server(&self, running: bool, queue: bool) -> bool {
        running
            && queue
            && !self.review
            && self.queued.is_empty()
            && self.ended.is_none()
            && self.interrupt.is_none()
            && !self.send_steers_after_interrupt
    }

    pub(super) fn review_started(&mut self) {
        self.review = true;
    }

    pub(super) fn review_ended(&mut self, ending: Ending) {
        self.review = false;
        self.ended = Some(ending);
    }

    /// Esc while a turn runs: with steers waiting, the interrupt sends
    /// them at once.
    pub(super) fn esc(&mut self) -> EscAction {
        if self.review && (!self.held.is_empty() || !self.queued.is_empty()) {
            return EscAction::WarnReview;
        }
        self.send_steers_after_interrupt = !self.steers.is_empty();
        EscAction::Interrupt
    }

    pub(super) fn begin_command(&mut self) -> uuid::Uuid {
        let id = uuid::Uuid::new_v4();
        self.pending_start = false;
        self.command = Some(id);
        id
    }

    pub(super) fn command_settled(&mut self, id: uuid::Uuid) {
        if self.command == Some(id) {
            self.command = None;
            self.waiting_for_view = true;
        }
    }

    pub(super) fn resume_after_command(&mut self, running: bool) -> bool {
        if !std::mem::take(&mut self.waiting_for_view)
            || self.pending_start
            || running
            || self.review
        {
            return false;
        }
        self.ended.get_or_insert(Ending::Finished);
        true
    }

    pub(super) fn starting(&mut self) {
        self.pending_start = true;
    }

    pub(super) fn ending(&self) -> Option<Ending> {
        self.ended
    }

    pub(super) fn prepend(&mut self, messages: Vec<UserMessage>) {
        for message in messages.into_iter().rev() {
            self.queued.push_front(message);
        }
    }

    pub(super) fn pop_for_server(&mut self) -> Option<UserMessage> {
        let next = self.queued.front()?;
        match next.kind {
            crate::user_message::InputKind::Command => None,
            crate::user_message::InputKind::Shell if next.command_body().trim().is_empty() => None,
            _ => self.queued.pop_front(),
        }
    }

    pub(super) fn request_interrupt(&mut self, target: AgentTurnAccepted) {
        self.interrupt.get_or_insert(Interrupt {
            target,
            sent: false,
        });
    }

    pub(super) fn interrupting(&self) -> bool {
        self.interrupt.is_some()
    }

    pub(super) fn pending_interrupt(&mut self) -> Option<AgentTurnAccepted> {
        let interrupt = self.interrupt.as_mut().filter(|i| !i.sent)?;
        interrupt.sent = true;
        Some(interrupt.target)
    }

    pub(super) fn finish_interrupt(&mut self, target: AgentTurnAccepted, accepted: bool) -> bool {
        if !self.interrupt.as_ref().is_some_and(|i| i.target == target) {
            return false;
        }
        self.interrupt = None;
        if !accepted {
            self.send_steers_after_interrupt = false;
        }
        true
    }

    pub(super) fn unsent(&mut self) -> impl Iterator<Item = UserMessage> + '_ {
        self.held
            .drain(..)
            .chain(
                self.steers
                    .drain(..)
                    .filter(|s| s.state == SteerState::Waiting)
                    .map(|s| s.message),
            )
            .chain(self.queued.drain(..))
    }

    pub(super) fn reset(&mut self) {
        // Late receipts must not refer to a new conversation's first steer.
        *self = Self {
            next_id: self.next_id,
            detached: std::mem::take(&mut self.detached),
            ..Default::default()
        };
    }

    pub(super) fn reconcile_steering(
        &mut self,
        session: hanafubuki_agent_session_types::AgentSessionId,
        running: Option<AgentTurnAccepted>,
        consumed: Option<(AgentTurnAccepted, u64)>,
    ) -> Option<UserMessage> {
        let mut unconfirmed = Vec::new();
        for (turn, steer) in std::mem::take(&mut self.detached) {
            if turn.session_id != session {
                self.detached.push((turn, steer));
                continue;
            }
            if let SteerState::Accepted(sequence) = steer.state {
                if consumed.is_some_and(|(owner, through)| owner == turn && sequence <= through) {
                    continue;
                }
                if running == Some(turn) {
                    self.steers.push(steer);
                    continue;
                }
            }
            unconfirmed.push(steer.message);
        }
        (!unconfirmed.is_empty()).then(|| UserMessage::join(unconfirmed))
    }

    pub(super) fn disconnected(&mut self, turn: Option<AgentTurnAccepted>) {
        if let Some(turn) = turn {
            for steer in std::mem::take(&mut self.steers) {
                if steer.state == SteerState::Waiting {
                    self.steers.push(steer);
                } else {
                    self.detached.push((turn, steer));
                }
            }
        }
        self.interrupt = None;
        self.send_steers_after_interrupt = false;
    }

    pub(super) fn finish_steer_hint_draw(&mut self, visible: bool) {
        self.steer_hint_drawn = visible && !self.steers.is_empty();
        self.just_consumed = false;
    }

    fn note_consumption(&mut self) {
        self.just_consumed = self.steer_hint_drawn && self.steers.is_empty();
    }

    pub(super) fn ignore_late_interrupt(&mut self) -> bool {
        self.steers.is_empty() && std::mem::take(&mut self.just_consumed)
    }

    /// Whether the interrupt that ends the turn sends the steers at once.
    pub(super) fn sends_steers_after_interrupt(&self) -> bool {
        self.send_steers_after_interrupt && !self.steers.is_empty()
    }

    /// Settles the queue after a turn's end, once no steer waits for its
    /// answer.
    pub(super) fn settle(&mut self) -> Option<Settled> {
        if self.interrupt.is_some()
            || self.command.is_some()
            || self.waiting_for_view
            || self
                .steers
                .iter()
                .any(|steer| steer.state == SteerState::Sent)
        {
            return None;
        }
        let ending = self.ended.take()?;
        let send_steers = std::mem::take(&mut self.send_steers_after_interrupt);
        let unread: Vec<UserMessage> = self.steers.drain(..).map(|steer| steer.message).collect();
        match ending {
            Ending::Interrupted if send_steers && !unread.is_empty() => {
                self.pending_start = true;
                Some(Settled::Start(UserMessage::join(unread)))
            }
            Ending::Interrupted => {
                let waiting: Vec<UserMessage> = self
                    .held
                    .drain(..)
                    .chain(unread)
                    .chain(self.queued.drain(..))
                    .collect();
                (!waiting.is_empty()).then(|| Settled::Restore(UserMessage::join(waiting)))
            }
            Ending::Finished => {
                self.held.extend(unread);
                let message = if self.held.is_empty() {
                    self.queued.pop_front()?
                } else {
                    UserMessage::join(std::mem::take(&mut self.held))
                };
                self.pending_start = true;
                Some(Settled::Start(message))
            }
        }
    }

    /// The compaction a message waited for ended: the oldest queued item
    /// starts, as after a turn's end.
    pub(super) fn compaction_ended(&mut self) {
        self.ended = Some(Ending::Finished);
    }

    /// Whether Tab items wait in the queue and no turn end is pending to
    /// release them.
    pub(super) fn has_queued(&self) -> bool {
        !self.queued.is_empty()
    }

    /// Gives `settle` a finished ending to release Tab items that queued
    /// while idle only for background work. Kept for one `advance` pass.
    pub(super) fn background_settled(&mut self) {
        if self.ended.is_none() && !self.queued.is_empty() {
            self.ended = Some(Ending::Finished);
        }
    }

    /// Holds Tab's queue while background work runs without leaving a
    /// finished ending behind: a later Enter on an idle session starts its
    /// own turn rather than joining the waiting queue.
    pub(super) fn background_waiting(&mut self) {
        if self.ended == Some(Ending::Finished) {
            self.ended = None;
        }
    }

    /// Tab queued messages while background work ran and the person asked
    /// to stop waiting: everything queued returns to the composer.
    pub(super) fn return_queued(&mut self) -> Vec<UserMessage> {
        std::mem::take(&mut self.held)
            .into_iter()
            .chain(self.queued.drain(..))
            .collect()
    }

    /// Whether Shift+Left takes a steer back: one is waiting for the turn
    /// to send it, and the turn still runs so it is this queue's to take.
    /// A turn that ended settles its steers itself, into the next turn or
    /// back into the composer, and Esc with steers waiting sends them, so
    /// neither leaves one to take back.
    fn steer_is_editable(&self) -> bool {
        self.ended.is_none()
            && !self.send_steers_after_interrupt
            && self
                .steers
                .iter()
                .any(|steer| steer.state == SteerState::Waiting)
    }

    /// Local items always follow the prefix already sent to the server.
    pub(super) fn pop_queued(&mut self) -> Option<UserMessage> {
        self.queued.pop_back()
    }

    pub(super) fn pop_editable(&mut self) -> Option<UserMessage> {
        if let Some(message) = self.pop_queued() {
            return Some(message);
        }
        if self.steer_is_editable() {
            if let Some(index) = self
                .steers
                .iter()
                .rposition(|steer| steer.state == SteerState::Waiting)
            {
                return Some(self.steers.remove(index).message);
            }
        }
        self.held.pop()
    }

    /// Whether anything waits, or a turn is about to start: editing an
    /// earlier message waits for it.
    pub(super) fn is_busy(&self) -> bool {
        self.pending_start
            || self.command.is_some()
            || self.waiting_for_view
            || self.ended.is_some()
            || !(self.steers.is_empty() && self.held.is_empty() && self.queued.is_empty())
    }

    pub(super) fn preview(&self) -> PendingInput {
        let text = UserMessage::queue_text;
        PendingInput {
            steers: self
                .steers
                .iter()
                .map(|steer| text(&steer.message))
                .collect(),
            held: self.held.iter().map(text).collect(),
            queued: self.queued.iter().map(text).collect(),
            steer_is_editable: self.steer_is_editable(),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests;

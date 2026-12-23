//! The app loop's two-level receive side. Terminal input and interactive
//! control events wake the loop first while ordinary Agent and frame work
//! stays in the original FIFO.

use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

use crate::app_event::AppEvent;

pub(crate) enum Dequeued {
    Event(AppEvent),
    Timeout,
    Disconnected,
    Empty,
}

pub(crate) struct InputReceiver {
    input: Receiver<AppEvent>,
    normal: Receiver<AppEvent>,
    commit_tick_pending: Option<std::sync::Arc<parking_lot::Mutex<bool>>>,
}

impl InputReceiver {
    pub(crate) fn from_receivers(input: Receiver<AppEvent>, normal: Receiver<AppEvent>) -> Self {
        Self {
            input,
            normal,
            commit_tick_pending: None,
        }
    }

    pub(crate) fn with_commit_tick_pending(
        mut self,
        pending: std::sync::Arc<parking_lot::Mutex<bool>>,
    ) -> Self {
        self.commit_tick_pending = Some(pending);
        self
    }

    pub(crate) fn recv_dequeued(&self, wait: Duration) -> Dequeued {
        match self.input.try_recv() {
            Ok(event) => return Dequeued::Event(event),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return Dequeued::Disconnected,
        }
        match self.normal.recv_timeout(wait) {
            Ok(event) => Dequeued::Event(event),
            Err(RecvTimeoutError::Timeout) => Dequeued::Timeout,
            Err(RecvTimeoutError::Disconnected) => Dequeued::Disconnected,
        }
    }

    pub(crate) fn try_dequeued(&self) -> Dequeued {
        match self.input.try_recv() {
            Ok(event) => return Dequeued::Event(event),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return Dequeued::Disconnected,
        }
        match self.normal.try_recv() {
            Ok(event) => Dequeued::Event(event),
            Err(TryRecvError::Empty) => Dequeued::Empty,
            Err(TryRecvError::Disconnected) => Dequeued::Disconnected,
        }
    }

    pub(crate) fn try_recv(&self) -> Result<AppEvent, TryRecvError> {
        match self.try_dequeued() {
            Dequeued::Event(event) => Ok(event),
            Dequeued::Empty => Err(TryRecvError::Empty),
            Dequeued::Disconnected => Err(TryRecvError::Disconnected),
            Dequeued::Timeout => Err(TryRecvError::Empty),
        }
    }

    pub(crate) fn recv_timeout(&self, wait: Duration) -> Result<AppEvent, RecvTimeoutError> {
        match self.recv_dequeued(wait) {
            Dequeued::Event(event) => Ok(event),
            Dequeued::Timeout => Err(RecvTimeoutError::Timeout),
            Dequeued::Disconnected => Err(RecvTimeoutError::Disconnected),
            Dequeued::Empty => Err(RecvTimeoutError::Timeout),
        }
    }

    pub(crate) fn release_pending_commit_tick_if_input_waiting(&self) {
        let Some(pending) = &self.commit_tick_pending else {
            return;
        };
        // Input is handled before the ordinary queue, so the commit tick has
        // not run when another input is already waiting.
        let has_input = matches!(
            self.input.try_recv(),
            Ok(_) | Err(TryRecvError::Disconnected)
        );
        if has_input {
            *pending.lock() = false;
        }
    }
}

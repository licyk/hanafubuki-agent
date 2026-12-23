//! The app loop's two-level receive side. Terminal input and interactive
//! control events wake the loop first while ordinary Agent and frame work
//! stays in the original FIFO.
//!
//! Both queues lead to one blocking wait, so input queued while the loop
//! sleeps ends that wait at once: the sender follows every priority event
//! with an [`AppEvent::InputQueued`] marker on the ordinary queue, which the
//! loop consumes and ignores. One marker covers a whole run of input, and a
//! stale one costs a single wake that finds nothing.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::app_event::AppEvent;

/// The longest the loop sleeps without a frame due.
pub(crate) const IDLE_WAIT: Duration = Duration::from_secs(3600);

/// Events taken off the loop's two queues, in that order.
pub(crate) struct InputReceiver {
    input: Receiver<AppEvent>,
    normal: Receiver<AppEvent>,
    /// The sender's flag for "input was queued and not woken yet": the loop
    /// clears it when it takes the marker, so the next input wakes it again.
    input_wake: Option<Arc<AtomicBool>>,
}

impl Default for InputReceiver {
    fn default() -> Self {
        let empty = || std::sync::mpsc::channel().1;
        Self {
            input: empty(),
            normal: empty(),
            input_wake: None,
        }
    }
}

impl InputReceiver {
    pub(crate) fn from_receivers(input: Receiver<AppEvent>, normal: Receiver<AppEvent>) -> Self {
        Self {
            input,
            normal,
            input_wake: None,
        }
    }

    pub(crate) fn with_input_wake(mut self, input_wake: Arc<AtomicBool>) -> Self {
        self.input_wake = Some(input_wake);
        self
    }

    /// The first event, in the order the loop handles them: everything the
    /// input queue holds, then one ordinary event.
    pub(crate) fn try_recv(&self) -> Result<AppEvent, TryRecvError> {
        loop {
            match self.input.try_recv() {
                Ok(event) => return Ok(event),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return Err(TryRecvError::Disconnected),
            }
            match self.normal.try_recv() {
                Ok(AppEvent::InputQueued) => self.clear_wake(),
                Ok(event) => return Ok(event),
                Err(error) => return Err(error),
            }
        }
    }

    /// [`Self::try_recv`], waiting up to `wait` for the first event when
    /// neither queue has one. Input queued meanwhile ends the wait at once,
    /// whether it was queued before the wait began or during it.
    pub(crate) fn recv_timeout(&self, wait: Duration) -> Result<AppEvent, RecvTimeoutError> {
        match self.try_recv() {
            Ok(event) => return Ok(event),
            Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
            Err(TryRecvError::Empty) => {}
        }
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.normal.recv_timeout(left) {
                Ok(AppEvent::InputQueued) => self.clear_wake(),
                Ok(event) => return Ok(event),
                Err(RecvTimeoutError::Timeout) => match self.try_recv() {
                    Ok(event) => return Ok(event),
                    Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
                    Err(TryRecvError::Empty) => return Err(RecvTimeoutError::Timeout),
                },
                Err(RecvTimeoutError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
            }
            match self.try_recv() {
                Ok(event) => return Ok(event),
                Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    fn clear_wake(&self) {
        if let Some(input_wake) = &self.input_wake {
            input_wake.store(false, Ordering::SeqCst);
        }
    }
}

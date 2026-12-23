// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The stream updates taken off the queue but not applied yet, merged.
//!
//! A stream commits its rows one cell at a time, so a long answer leaves many
//! updates waiting while a frame is slow. The updates of one stream merge
//! into the first: every committed row is kept, in the order it was
//! committed, while only the newest tail (`shown`) and the end (`ended`) are
//! worth applying, since a stale `shown` says what the tail showed and not
//! what it shows now.
//!
//! An update merges only into one pending for the same tail entry: the
//! loop applies everything pending before it handles any other event, so a
//! [`AppEvent::ConsolidateStream`] never overtakes the rows committed before
//! it, and the update that follows it starts a new entry.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::streaming::controller::StreamUpdate;

/// What the loop took off the queue but has not applied, oldest stream first.
#[derive(Default)]
pub(crate) struct Incoming {
    updates: VecDeque<StreamUpdate>,
}

impl Incoming {
    /// Queues `update`, into the one pending for its stream when the loop
    /// may still reach it.
    pub(crate) fn push(&mut self, update: StreamUpdate) {
        if let Some(pending) = self
            .updates
            .iter_mut()
            .find(|pending| Arc::ptr_eq(&pending.tail, &update.tail))
        {
            merge(pending, update);
            return;
        }
        self.updates.push_back(update);
    }

    /// Takes what is pending, for the loop to apply in order.
    pub(crate) fn take(&mut self) -> impl Iterator<Item = StreamUpdate> {
        std::mem::take(&mut self.updates).into_iter()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.updates.len()
    }

    #[cfg(test)]
    pub(crate) fn at(&self, index: usize) -> Option<&StreamUpdate> {
        self.updates.get(index)
    }
}

/// `into` takes `next`'s committed rows, its `shown` and its end: the rows
/// keep their order, and everything else only the latest says.
fn merge(into: &mut StreamUpdate, next: StreamUpdate) {
    into.committed.extend(next.committed);
    if next.shown.is_some() {
        into.shown = next.shown;
    }
    into.ended |= next.ended;
}

#[cfg(test)]
mod tests;

// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::AgentBridge;
use crate::app_event::AppEvent;
use crate::clipboard::reading::{Job, Reader};

impl AgentBridge {
    /// Clipboard and pasted paths always belong to the TUI's machine.
    pub(crate) fn read_paste(&self, reader: Reader, job: Job) {
        if job.slot.result().is_some() {
            return;
        }
        let sender = self.app_event_tx.unqueued();
        self.io.handle().spawn(async move {
            let Job { slot, source } = job;
            let result = tokio::task::spawn_blocking(move || reader.run(source))
                .await
                .unwrap_or_else(|error| Err(format!("Could not read pasted content: {error}")));
            sender.send(AppEvent::PasteReady(slot, Box::new(result)));
        });
    }
}

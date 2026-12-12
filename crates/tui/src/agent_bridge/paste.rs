// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::AgentBridge;
use crate::app_event::AppEvent;
use crate::clipboard::reading::{Job, Reader};

impl AgentBridge {
    pub(crate) fn preview_attachment(
        &self,
        id: uuid::Uuid,
        attachment: hanafubuki_agent_session_types::AgentImageAttachmentRef,
    ) {
        let backend = self.backend.clone();
        let sender = self.app_event_tx.unqueued();
        let session = self.session_id();
        self.io.handle().spawn(async move {
            let preview = async {
                let url = backend
                    .preview_attachment(session?, attachment)
                    .await
                    .ok()?;
                tokio::task::spawn_blocking(move || {
                    use crate::sidebar_files::{DocumentContent, ImagePreview};
                    use base64::{engine::general_purpose::STANDARD, Engine};
                    let bytes = STANDARD
                        .decode(url.strip_prefix("data:image/png;base64,")?)
                        .ok()?;
                    match DocumentContent::decode(bytes, std::path::Path::new("attachment")).ok()? {
                        DocumentContent::Image { pixels, .. } => {
                            Some(Box::new(ImagePreview::new(pixels)))
                        }
                        _ => None,
                    }
                })
                .await
                .ok()?
            }
            .await;
            sender.send(AppEvent::AttachmentPreview(id, preview));
        });
    }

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

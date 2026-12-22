// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The patch the model is still writing: each call's preview is an entry of
//! its own, repainted in place as its input streams, and the call that
//! starts takes that entry over (`PatchPreviewCell::take_over`). One
//! assistant step may emit several calls at once, so the entries are kept
//! by the call's id.

use std::sync::Arc;

use super::ChatWidget;
use crate::history_cell::{self, LiveCell};

impl ChatWidget {
    /// The patch still being written shows as its own entry, so the status
    /// line keeps saying **Working**: one update replaces the entry in
    /// place, and the call that starts takes the entry over, which is then
    /// the call's own (`PatchPreviewCell::take_over`) rather than a second
    /// entry beside it.
    ///
    /// One assistant step may emit several calls at once, and each one's
    /// input streams as its own preview: the entries are kept by the call's
    /// id, so the frames of one call never finish another's entry and leave
    /// a `Previewing` header that no call takes over.
    pub(super) fn on_patch_preview(
        &mut self,
        call_id: String,
        preview: hanafubuki_agent_contracts::AgentPatchPreview,
    ) {
        let existing = self
            .live_patch_preview
            .iter()
            .position(|(id, _)| id == &call_id)
            // A server that names the call only in its done event sent the
            // frames before it under no id: the done frame is that same
            // preview's, and the entry it started takes the call's id.
            .or_else(|| {
                (!call_id.is_empty())
                    .then(|| {
                        self.live_patch_preview
                            .iter()
                            .position(|(id, _)| id.is_empty())
                    })
                    .flatten()
            });
        if let Some(index) = existing {
            self.live_patch_preview[index].0 = call_id;
            let cell = self.live_patch_preview[index].1.clone();
            cell.update(|cell| cell.update(preview));
            self.request_redraw();
            return;
        }
        if preview.files.is_empty() {
            return;
        }
        let cell = LiveCell::new(history_cell::PatchPreviewCell::new(
            call_id.clone(),
            preview,
            self.turn_details().entry(),
        ));
        self.insert_live_entry(cell.clone());
        self.live_patch_preview.push((call_id, cell));
    }

    /// The preview of the call `call_id` takes the entry of that call's
    /// preview over: the one the preview wrote for it, not another call's
    /// preview standing beside it. A preview that went out under no call id
    /// (a server that names the call only in its done event) belongs to the
    /// call that starts while it is the only one waiting.
    pub(super) fn take_patch_preview(
        &mut self,
        call_id: &str,
    ) -> Option<Arc<LiveCell<history_cell::PatchPreviewCell>>> {
        if let Some(index) = self
            .live_patch_preview
            .iter()
            .position(|(id, _)| id == call_id)
        {
            return Some(self.live_patch_preview.remove(index).1);
        }
        self.live_patch_preview
            .iter()
            .position(|(id, _)| id.is_empty())
            .map(|index| self.live_patch_preview.remove(index).1)
    }

    /// The turn ended, or its previews were given up: a preview no call took
    /// over stays as it last stood, done.
    pub(super) fn finish_patch_preview(&mut self) {
        for (_, cell) in std::mem::take(&mut self.live_patch_preview) {
            cell.update(|cell| cell.finish());
            self.complete_live_entry(cell);
        }
    }
}

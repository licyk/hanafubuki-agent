// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The chat's images: what the app attaches to the draft (the clipboard's
//! image, Ctrl+V), and the message with images a model is known not to
//! read, refused before it is sent with its draft kept (Codex's
//! `image_inputs_not_supported_message`, there at the paste). The session
//! says what it knows ([`SessionStatus::images_refused`]); while nothing
//! says, the message is sent and the Agent's own fallback applies.
//!
//! [`SessionStatus::images_refused`]: crate::agent_bridge::SessionStatus

use super::ChatWidget;
use crate::user_message::UserMessage;

impl ChatWidget {
    pub(crate) fn attachment_preview(
        &mut self,
        id: uuid::Uuid,
        preview: Option<Box<crate::sidebar_files::ImagePreview>>,
    ) {
        self.bottom_pane.composer.attachment_preview(id, preview);
        self.request_redraw();
    }

    pub(crate) fn take_attachment_placement(&self) -> Option<crate::sidebar_files::ImagePlacement> {
        self.bottom_pane.composer.take_attachment_placement()
    }

    pub(crate) fn paste_clipboard(&mut self, trigger: crate::clipboard::reading::Trigger) {
        if self.bottom_pane.no_modal_or_popup_active() && self.bottom_pane.composer_takes_images() {
            self.bottom_pane.composer.paste_clipboard(trigger);
            self.request_redraw();
        }
    }

    pub(crate) fn finish_paste(&mut self) {
        self.bottom_pane.composer.finish_paste();
        self.finish_question_pastes();
        self.request_redraw();
    }

    pub(crate) fn paste_pending(&self) -> bool {
        self.bottom_pane.composer.paste_pending()
    }

    pub(crate) fn cancel_paste(&mut self) -> bool {
        if self.bottom_pane.no_modal_or_popup_active() && self.bottom_pane.composer.cancel_paste() {
            self.request_redraw();
            return true;
        }
        false
    }

    /// Why `message` is not sent: it has images, and the session's model
    /// is known to read none.
    pub(super) fn images_refusal(&self, message: &UserMessage) -> Option<String> {
        if message.images.is_empty() {
            return None;
        }
        let status = self.appearance.values().status.as_ref()?;
        let why = status.images_refused.as_ref()?;
        Some(format!(
            "This model does not read images ({why}); remove the image or switch with /model."
        ))
    }
}

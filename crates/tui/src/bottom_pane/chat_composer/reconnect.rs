// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::{ActivePopup, ChatComposer, InputKind};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    #[default]
    Ready,
    Disconnected,
    Unavailable,
    Syncing,
}

impl Access {
    pub(crate) fn notice(self) -> Option<&'static str> {
        match self {
            Self::Ready => None,
            Self::Disconnected => {
                Some("Disconnected · /remote local or /remote <endpoint> to reconnect")
            }
            Self::Unavailable => {
                Some("Session unavailable · /resume to take control or /new to start a chat")
            }
            Self::Syncing => Some("Checking queued inputs…"),
        }
    }

    pub(crate) fn allows(self, name: &str) -> bool {
        self == Self::Ready
            || matches!(name, "exit" | "close")
            || self != Self::Syncing
                && (name == "remote"
                    || self == Self::Unavailable && matches!(name, "resume" | "new"))
    }
}

impl ChatComposer {
    pub(crate) fn set_access(&mut self, access: Access) {
        if self.access == access {
            return;
        }
        self.access = access;
        let selected = match &self.active_popup {
            ActivePopup::Command(popup) => popup.selected_item(),
            _ => None,
        };
        self.active_popup = ActivePopup::None;
        self.sync_popups();
        if let ActivePopup::Command(popup) = &mut self.active_popup {
            if let Some(selected) = selected {
                popup.restore_selection(selected);
            }
        }
    }

    pub(super) fn submission_blocked(&self, queue: bool) -> bool {
        let Some(reason) = self.access.notice() else {
            return false;
        };
        if !queue
            && self.input_kind() == InputKind::Command
            && self.images.is_empty()
            && self.pending_pastes.is_empty()
            && !self.textarea.text().contains(['\n', '\r'])
            && self
                .command
                .as_ref()
                .is_some_and(|c| c.is_current() && self.access.allows(&c.name))
        {
            return false;
        }
        self.report_slash_error(reason.into());
        true
    }
}

// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::ChatComposer;
use crate::bottom_pane::textarea::Fragment;
use crate::user_message::{image_label, MessageImage};
use hanafubuki_agent_session_types::MAXIMUM_USER_IMAGES_PER_MESSAGE;
use std::sync::Arc;

enum Payload {
    Mention(String),
    Paste(String),
    Image(MessageImage),
    Command(Option<Arc<crate::commands::Choice>>),
    Text,
}

pub(super) struct Register {
    fragment: Fragment,
    payloads: Vec<Payload>,
}

impl ChatComposer {
    pub(super) fn remember_fragment(&mut self, fragment: Fragment) {
        let payloads = fragment
            .spans()
            .map(|(range, link, command)| {
                let label = &fragment.text[range];
                if let Some(link) = link {
                    return Payload::Mention(link.into());
                }
                if command {
                    return Payload::Command(self.command.clone());
                }
                if let Some((_, text)) = self.pending_pastes.iter().find(|(name, _)| name == label)
                {
                    return Payload::Paste(text.clone());
                }
                if let Some((_, image)) = self
                    .images
                    .iter()
                    .enumerate()
                    .find(|(i, _)| image_label(*i + 1) == label)
                {
                    return Payload::Image(image.clone());
                }
                Payload::Text
            })
            .collect();
        self.register = Some(Arc::new(Register { fragment, payloads }));
    }

    /// Allocate new placeholders per insertion. A repeated yank must leave
    /// both copies independently removable even when their contents match.
    pub(super) fn paste_register(&mut self, count: usize) {
        let Some(register) = self.register.clone() else {
            return;
        };
        let images = register
            .payloads
            .iter()
            .filter(|p| matches!(p, Payload::Image(_)))
            .count()
            .saturating_mul(count);
        if images != 0 {
            if let Err(why) = self.image_attachable() {
                return self.report_slash_error(why);
            }
            if images > MAXIMUM_USER_IMAGES_PER_MESSAGE.saturating_sub(self.images.len()) {
                return self.report_slash_error(format!(
                    "A message carries at most {MAXIMUM_USER_IMAGES_PER_MESSAGE} images."
                ));
            }
        }
        self.replace_selection();
        let at_start = self.textarea.cursor() == 0;
        let text = &register.fragment.text;
        for _ in 0..count {
            let mut copied = 0;
            for ((range, _, _), payload) in register.fragment.spans().zip(&register.payloads) {
                self.textarea.insert_str(&text[copied..range.start]);
                copied = range.end;
                let label = &text[range];
                match payload {
                    Payload::Paste(actual) => {
                        let new = self.next_large_paste_placeholder(actual.chars().count());
                        self.textarea.insert_element(&new);
                        self.pending_pastes.push((new, actual.clone()));
                    }
                    Payload::Image(image) => {
                        self.textarea
                            .insert_element(&image_label(self.images.len() + 1));
                        self.images.push(image.clone());
                    }
                    Payload::Mention(link) => {
                        let start = self.textarea.cursor();
                        self.textarea.insert_str(label);
                        self.textarea
                            .mark_link(start..start + label.len(), link.clone());
                    }
                    Payload::Command(choice) => {
                        if self.textarea.cursor() == 0 {
                            self.command = choice.clone();
                        }
                        self.textarea.insert_str(label);
                    }
                    Payload::Text => self.textarea.insert_str(label),
                }
            }
            self.textarea.insert_str(&text[copied..]);
        }
        if at_start && !text.is_empty() {
            self.absorb_prefix();
        }
    }
}

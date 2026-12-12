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
    linewise: bool,
    literal_slash: bool,
    payloads: Vec<Payload>,
}

impl ChatComposer {
    pub(super) fn remember_fragment(&mut self, fragment: Fragment) {
        self.capture_register(fragment, false);
    }

    pub(super) fn capture_register(&mut self, fragment: Fragment, linewise: bool) {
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
        self.register = Some(Arc::new(Register {
            linewise,
            literal_slash: self.prefix == super::Prefix::LiteralSlash,
            fragment,
            payloads,
        }));
    }

    /// Allocate new placeholders per insertion. A repeated yank must leave
    /// both copies independently removable even when their contents match.
    pub(super) fn paste_register(&mut self, count: usize) {
        let Some(register) = self.register.clone() else {
            return;
        };
        self.put_register(&register, count, None);
    }

    pub(super) fn vim_put(&mut self, before: bool, count: usize) -> bool {
        let Some(register) = self.register.clone() else {
            return false;
        };
        let size = self.textarea.text().len();
        self.put_register(&register, count, Some(before));
        self.textarea.text().len() != size
    }

    pub(super) fn put_register(
        &mut self,
        register: &Register,
        count: usize,
        vim_before: Option<bool>,
    ) {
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
        let linewise = vim_before.is_some() && register.linewise;
        let text = &register.fragment.text;
        let mut following = false;
        if let Some(before) = vim_before {
            let t = &mut self.textarea;
            if linewise && !t.is_empty() {
                if before {
                    t.set_cursor(t.beginning_of_current_line());
                    following = true;
                } else {
                    let end = t.end_of_current_line();
                    if end == t.text().len() {
                        t.set_cursor(end);
                        t.insert_str("\n");
                    } else {
                        t.set_cursor(end + 1);
                        following = true;
                    }
                }
            } else if !before {
                t.set_cursor(t.next_atomic_boundary(t.cursor()));
            }
        }
        let start = self.textarea.cursor();
        for i in 0..count {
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
            let rest = &text[copied..];
            if linewise {
                self.textarea
                    .insert_str(rest.strip_suffix('\n').unwrap_or(rest));
                if following || i + 1 < count {
                    self.textarea.insert_str("\n");
                }
            } else {
                self.textarea.insert_str(rest);
            }
        }
        if start == 0 && !text.is_empty() {
            if register.literal_slash
                && text.starts_with('/')
                && self.prefix == super::Prefix::Normal
            {
                self.prefix = super::Prefix::LiteralSlash;
            } else if vim_before.is_none() {
                self.absorb_prefix();
            }
        }
        if linewise {
            self.textarea.set_cursor(start);
            if vim_before == Some(true) {
                let non_blank = self.textarea.first_non_blank_of_current_line();
                self.textarea.set_cursor(
                    if non_blank == self.textarea.end_of_current_line() && non_blank > start {
                        self.textarea.prev_atomic_boundary(non_blank)
                    } else {
                        non_blank
                    },
                );
            }
        } else if vim_before == Some(true) {
            self.textarea.set_cursor(if text.contains('\n') {
                start
            } else {
                self.textarea.prev_atomic_boundary(self.textarea.cursor())
            });
        }
    }
}

// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! A message the person sends: its text and the images it carries. Each
//! image stands in the text as its label, `[Image #N]`, numbered from 1 in
//! the order of `images` (Codex's `local_image_label_text`): the model
//! reads the text with its labels, then the images in that order, so
//! "compare [Image #2] with [Image #1]" names them. Local messages keep
//! exact element positions. Without them a received message uses the first
//! occurrence of each label.

use std::ops::Range;
use std::path::PathBuf;

#[cfg(test)]
use hanafubuki_agent::DesktopAgentImageInput;
use hanafubuki_agent_session_types::AgentImageAttachmentRef;

/// Captured before expanding elements or trimming text. A restored message
/// keeps its intent even when it has exactly the spelling of a command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum InputKind {
    #[default]
    Message,
    Shell,
    Command,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserMessage {
    pub(crate) kind: InputKind,
    /// Keep the registration selected by the user across queueing and recall.
    pub(crate) command: Option<std::sync::Arc<crate::commands::Choice>>,
    /// Original elements in expanded UTF-8 text, in text order.
    pub(crate) elements: Vec<InlineElement>,
    pub text: String,
    pub images: Vec<MessageImage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlineElement {
    pub(crate) range: Range<usize>,
    pub(crate) kind: InlineKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineKind {
    Paste,
    Image(usize),
}

/// An image a message carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageImage {
    pub source: ImageSource,
    /// What the transcript calls it: its file's name.
    pub name: String,
}

impl MessageImage {
    pub(crate) fn is_attachment(&self) -> bool {
        matches!(self.source, ImageSource::Attachment(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageSource {
    /// A file of the person's, attached where it is: a pasted path, or a
    /// file copied in a file manager. Never removed.
    File(PathBuf),
    Workspace(PathBuf),
    /// Owned jointly by the composer, queue, history and in-flight requests.
    Pasted(std::sync::Arc<PastedFile>),
    /// One of the session's attachments: an image of an earlier message
    /// being edited.
    Attachment(AgentImageAttachmentRef),
}

/// Both the live preview and the transcript show the answer in someone's
/// words while sending and copying the actual user message.
pub(crate) fn display_text(message: &str) -> String {
    let answers = hanafubuki_agent_session_types::AgentAsyncQuestionReply::from_message(message);
    if answers.is_empty() {
        return crate::mention_codec::display_text(message);
    }
    answers
        .into_iter()
        .map(|reply| format!("{} → {}", reply.question, reply.answer))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn prompt_preview(text: &str, has_images: bool) -> Option<String> {
    let plain = crate::text_formatting::strip_terminal_controls(&display_text(text));
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        has_images.then(|| "[Image]".into())
    } else {
        Some(line)
    }
}

/// The label image `number` (from 1) has in a message's text.
pub(crate) fn image_label(number: usize) -> String {
    format!("[Image #{number}]")
}

/// Where the labels of a message with `count` images are in `text`, each
/// label's first appearance, in the text's order, with its number.
pub(crate) fn label_ranges(text: &str, count: usize) -> Vec<(Range<usize>, usize)> {
    let mut seen = vec![false; count];
    labels(text)
        .filter(|(_, number)| {
            (1..=count).contains(number) && !std::mem::replace(&mut seen[number - 1], true)
        })
        .collect()
}

/// Every `[Image #N]` in `text`.
fn labels(text: &str) -> impl Iterator<Item = (Range<usize>, usize)> + '_ {
    const OPEN: &str = "[Image #";
    text.match_indices(OPEN).filter_map(move |(start, _)| {
        let rest = &text[start + OPEN.len()..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 || !rest[digits..].starts_with(']') {
            return None;
        }
        let number = rest[..digits].parse().ok()?;
        Some((start..start + OPEN.len() + digits + 1, number))
    })
}

impl From<&str> for UserMessage {
    fn from(text: &str) -> Self {
        Self::from_text(text)
    }
}

impl UserMessage {
    pub(crate) fn is_empty(&self) -> bool {
        self.images.is_empty() && self.text.trim().is_empty()
    }

    pub(crate) fn queue_text(&self) -> String {
        if self.text.is_empty() && !self.images.is_empty() {
            "[Image]".into()
        } else {
            display_text(&self.text)
        }
    }

    /// A message with no image.
    pub(crate) fn from_text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Only the editor knows which label was inserted as an attachment.
    /// Reconstruct that information once for messages from other clients.
    pub(crate) fn received(text: String, images: Vec<MessageImage>) -> Self {
        let elements = if images.is_empty() {
            Vec::new()
        } else {
            label_ranges(&text, images.len())
                .into_iter()
                .map(|(range, number)| InlineElement {
                    range,
                    kind: InlineKind::Image(number),
                })
                .collect()
        };
        Self {
            text,
            images,
            elements,
            ..Self::default()
        }
    }

    /// Only for an explicit command line, e.g. running an input preset.
    pub(crate) fn interactive(text: String) -> Self {
        let kind = match text.as_bytes().first() {
            Some(b'!') => InputKind::Shell,
            Some(b'/') => InputKind::Command,
            _ => InputKind::Message,
        };
        Self {
            kind,
            ..Self::from_text(text)
        }
    }

    pub(crate) fn shell(command: &str) -> Self {
        Self {
            kind: InputKind::Shell,
            ..Self::from_text(format!("!{command}"))
        }
    }

    pub(crate) fn into_arguments(mut self, args: &str) -> Self {
        self.keep_text(self.text.len() - args.len()..self.text.len());
        self.kind = InputKind::Message;
        self.command = None;
        self
    }

    pub(crate) fn command_body(&self) -> &str {
        self.text.strip_prefix('!').unwrap_or(&self.text)
    }

    pub(crate) fn keep_text(&mut self, range: Range<usize>) {
        self.elements.retain_mut(|element| {
            let part = &mut element.range;
            part.start = part.start.saturating_sub(range.start);
            part.end = part.end.min(range.end).saturating_sub(range.start);
            part.start < part.end
        });
        self.text.truncate(range.end);
        self.text.drain(..range.start);
    }

    pub(crate) fn prepend(&mut self, prefix: &str) {
        self.text.insert_str(0, prefix);
        for element in &mut self.elements {
            element.range.start += prefix.len();
            element.range.end += prefix.len();
        }
    }

    /// A message read back from the history store, which keeps its text
    /// only: the labels of the images it had are dropped, so none is sent
    /// as text standing for an image that is not there.
    pub(crate) fn stored(text: &str) -> Self {
        Self::from_text(replace_labels(text, labels(text).collect(), |_| None))
    }

    /// Messages sent as one, a line each: each one's images follow the
    /// ones before, its labels renumbered after theirs.
    pub(crate) fn join(messages: impl IntoIterator<Item = UserMessage>) -> Self {
        let mut joined = Self::default();
        for (index, mut message) in messages.into_iter().enumerate() {
            joined.command = if index == 0 {
                message.command.take()
            } else {
                None
            };
            joined.kind = if index == 0 {
                message.kind
            } else {
                InputKind::Message
            };
            if index > 0 {
                joined.text.push('\n');
            }
            let offset = joined.images.len();
            message.renumber(|number| Some(number + offset));
            let start = joined.text.len();
            joined
                .elements
                .extend(message.elements.into_iter().map(|mut element| {
                    element.range.start += start;
                    element.range.end += start;
                    element
                }));
            joined.text.push_str(&message.text);
            joined.images.extend(message.images);
        }
        joined
    }

    /// The message with missing clipboard files left out, their labels with them, and the rest
    /// renumbered.
    pub(crate) fn available(mut self) -> Self {
        let kept: Vec<bool> = self
            .images
            .iter()
            .map(|image| match &image.source {
                ImageSource::Pasted(file) => file.path.is_file(),
                ImageSource::Workspace(_) | ImageSource::File(_) | ImageSource::Attachment(_) => {
                    true
                }
            })
            .collect();
        if kept.iter().all(|kept| *kept) {
            return self;
        }
        let mut numbers = Vec::with_capacity(kept.len());
        let mut next = 0;
        for kept in &kept {
            numbers.push(kept.then(|| {
                next += 1;
                next
            }));
        }
        self.renumber(|number| numbers[number - 1]);
        self.images = self
            .images
            .into_iter()
            .zip(kept)
            .filter_map(|(image, kept)| kept.then_some(image))
            .collect();
        self
    }

    /// The text with each image's label renumbered by `number`, or dropped
    /// where it gives none.
    fn renumber(&mut self, number: impl Fn(usize) -> Option<usize>) {
        if self.images.is_empty() {
            return;
        }
        let mut shift = 0;
        self.elements.retain_mut(|element| {
            let range = &mut element.range;
            range.start = range.start.saturating_add_signed(shift);
            range.end = range.end.saturating_add_signed(shift);
            let InlineKind::Image(old) = element.kind else {
                return true;
            };
            let new = number(old);
            if new == Some(old) {
                return true;
            }
            let label = new.map(image_label).unwrap_or_default();
            shift += label.len() as isize - range.len() as isize;
            self.text.replace_range(range.clone(), &label);
            range.end = range.start + label.len();
            let Some(new) = new else { return false };
            element.kind = InlineKind::Image(new);
            true
        });
    }

    /// The images as the Agent reads them.
    #[cfg(test)]
    pub(crate) fn request_images(&self) -> Vec<DesktopAgentImageInput> {
        self.images
            .iter()
            .map(|image| {
                let (path, attachment) = match &image.source {
                    // Attached only when it is UTF-8 (`image_file::inspect`).
                    ImageSource::Workspace(path) | ImageSource::File(path) => {
                        (Some(path.to_string_lossy().into_owned()), None)
                    }
                    ImageSource::Pasted(file) => {
                        (Some(file.path.to_string_lossy().into_owned()), None)
                    }
                    ImageSource::Attachment(attachment) => (None, Some(attachment.clone())),
                };
                DesktopAgentImageInput {
                    path,
                    attachment,
                    display_name: image.name.clone(),
                    detail: Default::default(),
                }
            })
            .collect()
    }

    /// What the transcript shows of its images, `[Image #N: name]` each.
    pub(crate) fn image_rows(&self) -> Vec<String> {
        image_rows(self.images.iter().map(|image| image.name.as_str()))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct PastedFile {
    pub(crate) path: PathBuf,
}

impl ImageSource {
    pub(crate) fn pasted(path: PathBuf) -> Self {
        Self::Pasted(std::sync::Arc::new(PastedFile { path }))
    }
}

impl Drop for PastedFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `[Image #N: name]` for each of `names`, numbered from 1.
pub(crate) fn image_rows<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    names
        .into_iter()
        .enumerate()
        .map(|(index, name)| format!("[Image #{}: {name}]", index + 1))
        .collect()
}

/// `text` with each of `ranges`' labels replaced by `number`'s, or removed
/// where it gives none.
fn replace_labels(
    text: &str,
    ranges: Vec<(Range<usize>, usize)>,
    number: impl Fn(usize) -> Option<usize>,
) -> String {
    let mut result = String::with_capacity(text.len());
    let mut copied = 0;
    for (range, old) in ranges {
        result.push_str(&text[copied..range.start]);
        if let Some(new) = number(old) {
            result.push_str(&image_label(new));
        }
        copied = range.end;
    }
    result.push_str(&text[copied..]);
    result
}

#[cfg(test)]
mod tests;

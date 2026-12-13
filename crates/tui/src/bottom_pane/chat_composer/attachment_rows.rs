// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::ChatComposer;
use crate::{
    app_event::AppEvent,
    keymap::{self, Action},
    sidebar_files::{ImagePlacement, ImagePreview},
    user_message::{image_label, ImageSource},
};
use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
    style::Stylize,
    text::Line,
    widgets::Widget,
};
use std::cell::RefCell;
use uuid::Uuid;

/// Only the focused attachment requests a bounded preview.
#[derive(Default)]
pub(super) struct Rows {
    selected: Option<Selected>,
    press: crate::interaction::Press<(usize, ImageSource)>,
    hits: RefCell<Vec<(Rect, (usize, ImageSource))>>,
    placement: RefCell<Option<ImagePlacement>>,
}

struct Selected {
    index: usize,
    id: Uuid,
    preview: Preview,
}

enum Preview {
    Loading,
    Unavailable,
    Ready(RefCell<Box<ImagePreview>>),
}

impl ChatComposer {
    pub(crate) fn attachment_selected(&self) -> bool {
        self.attachment_rows.selected.is_some()
    }
    pub(crate) fn clear_attachment_focus(&mut self) -> bool {
        self.attachment_rows.selected.take().is_some()
    }

    pub(crate) fn attachment_preview(&mut self, id: Uuid, preview: Option<Box<ImagePreview>>) {
        if let Some(selected) = self
            .attachment_rows
            .selected
            .as_mut()
            .filter(|s| s.id == id)
        {
            selected.preview =
                preview.map_or(Preview::Unavailable, |p| Preview::Ready(RefCell::new(p)));
        }
    }

    pub(crate) fn take_attachment_placement(&self) -> Option<ImagePlacement> {
        self.attachment_rows.placement.take()
    }

    fn server_images(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.images
            .iter()
            .enumerate()
            .filter_map(|(i, img)| img.is_attachment().then_some(i))
    }

    fn focus_attachment(&mut self, index: usize) {
        if self
            .attachment_rows
            .selected
            .as_ref()
            .is_some_and(|s| s.index == index)
        {
            return;
        }
        let Some(ImageSource::Attachment(reference)) = self.images.get(index).map(|i| &i.source)
        else {
            return;
        };
        let id = Uuid::new_v4();
        self.app_event_tx
            .send(AppEvent::PreviewAttachment(id, Box::new(reference.clone())));
        self.textarea.clear_selection();
        self.edits.separate();
        self.history.cancel_pending_navigation();
        self.attachment_rows.selected = Some(Selected {
            index,
            id,
            preview: Preview::Loading,
        });
    }

    pub(super) fn attachment_key(&mut self, key: &KeyEvent) -> bool {
        if self.images.is_empty() || self.popup_active() {
            return false;
        }
        let pressed = |action| keymap::matches(action, key);
        let selected = self.attachment_rows.selected.as_ref().map(|s| s.index);
        if pressed(Action::MoveUp) && (selected.is_some() || self.textarea.cursor() == 0) {
            let previous = self
                .server_images()
                .rev()
                .find(|&n| selected.is_none_or(|i| n < i));
            if let Some(index) = previous {
                self.focus_attachment(index);
                return true;
            }
            return selected.is_some();
        }
        let Some(index) = selected else {
            return false;
        };
        if pressed(Action::MoveDown) {
            let next = self.server_images().find(|&n| n > index);
            if let Some(index) = next {
                self.focus_attachment(index);
            } else {
                self.clear_attachment_focus();
            }
            return true;
        }
        if pressed(Action::DeleteBackward) || pressed(Action::DeleteForward) {
            self.direct_edit(|c| c.delete_attachment(index));
            return true;
        }
        self.clear_attachment_focus();
        key.code == KeyCode::Esc
    }

    fn delete_attachment(&mut self, index: usize) {
        let label = image_label(index + 1);
        let found = self
            .textarea
            .text_element_ranges()
            .find(|range| self.textarea.text()[range.clone()] == label);
        if let Some(range) = found {
            self.textarea.replace_range(range, "");
        }
        self.drop_deleted_images(&[label]);
        let next = self
            .server_images()
            .find(|&i| i >= index)
            .or_else(|| self.server_images().next_back());
        if let Some(next) = next {
            self.focus_attachment(next);
        }
    }

    pub(super) fn attachment_hover(&self, out: &mut Vec<Rect>) {
        out.extend(
            self.attachment_rows
                .hits
                .borrow()
                .iter()
                .map(|(rect, _)| *rect),
        );
    }

    pub(super) fn cancel_attachment_press(&mut self) {
        self.attachment_rows.press.cancel();
    }

    pub(super) fn attachment_mouse(&mut self, event: MouseEvent) -> bool {
        let rows = &mut self.attachment_rows;
        let target = rows.press.click(event, rows.hits.get_mut());
        if event.kind == MouseEventKind::Down(MouseButton::Left) {
            if rows.press.origin().is_some() {
                return true;
            }
            self.clear_attachment_focus();
        }
        if let Some((index, source)) = target {
            if self
                .images
                .get(index)
                .is_some_and(|img| img.source == source)
            {
                self.flush_pending_paste();
                self.focus_attachment(index);
            }
            return true;
        }
        false
    }

    pub(super) fn attachment_height(&self) -> u16 {
        // Allow space for a thumbnail above the caret without displacing
        // the text at small terminal heights.
        self.server_images().count() as u16 + if self.attachment_selected() { 5 } else { 0 }
    }

    pub(super) fn paint_attachments(&self, composer: Rect, textarea: Rect, buf: &mut Buffer) {
        let state = &self.attachment_rows;
        state.placement.take();
        let mut hits = state.hits.borrow_mut();
        hits.clear();
        let top = composer.y.saturating_add(1);
        let height = textarea.y.saturating_sub(top);
        if height == 0 || textarea.is_empty() {
            return;
        }
        let selected = state.selected.as_ref();
        let count = self.server_images().count();
        let rows = count.min(usize::from(height));
        let first = selected
            .and_then(|s| self.server_images().position(|i| i == s.index))
            .map_or(0, |i| (i + 1).saturating_sub(rows));
        for (y, i) in self.server_images().skip(first).take(rows).enumerate() {
            let area = Rect::new(textarea.x, top + y as u16, textarea.width, 1);
            let name = crate::text_formatting::strip_terminal_controls(&self.images[i].name);
            let label = format!("[Image #{}: {name}]", i + 1);
            let mut row = Line::from(label).cyan();
            if let Some(selection) = selected.filter(|s| s.index == i) {
                let title = match selection.preview {
                    Preview::Loading => "Loading image",
                    Preview::Unavailable => "Preview unavailable",
                    Preview::Ready(_) => "Image preview",
                };
                row = Line::from(format!("{title} · {row}")).cyan().reversed();
            }
            row.render(area, buf);
            hits.push((area, (i, self.images[i].source.clone())));
        }
        if let Some(Selected {
            preview: Preview::Ready(image),
            ..
        }) = selected
        {
            let area = Rect::new(
                textarea.x,
                top + rows as u16,
                textarea.width,
                height - rows as u16,
            );
            state.placement.replace(image.borrow_mut().paint(area, buf));
        }
    }
}

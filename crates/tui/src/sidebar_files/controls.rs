//! Controls shared by the sidebar document reader and read-only conversations.

use crate::footer_hint::{Footer, Hint};
use crate::keymap::{self, Action};
use ratatui::layout::Rect;

use super::FileTarget;

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ReaderAction {
    Key(crate::key_hint::KeyBinding),
    Focus,
    Find,
    Select,
    NextLink,
    Open(FileTarget),
    ClearLink,
    ClearLocation,
    Back,
}

pub(crate) enum ReaderPage<'a> {
    Text {
        markdown: bool,
        location: bool,
        link: Option<&'a FileTarget>,
    },
    Watch,
    Image,
    Notice,
}

pub(crate) fn reader_footer(
    area: Rect,
    focused: bool,
    page: ReaderPage<'_>,
) -> Footer<ReaderAction> {
    use crate::key_hint::plain;
    use ratatui::crossterm::event::KeyCode::*;
    use ReaderAction as A;
    let map = keymap::current();
    let mut hints = Vec::new();
    if !focused {
        if let Some(keys) = map.primary_label(Action::FocusPaneRight) {
            hints.push(Hint::key(&keys, "focus", Some(A::Focus), 8).grouped());
        }
    }
    if matches!(page, ReaderPage::Text { .. } | ReaderPage::Watch) {
        if focused {
            hints.push(Hint::keys(
                [("↑", A::Key(plain(Up))), ("↓", A::Key(plain(Down)))],
                "read",
                2,
            ));
        }
        let find = map.primary_label(Action::FindTranscript);
        hints.push(
            Hint::control(focused, find.as_deref().unwrap_or("/"), "find", A::Find, 6).grouped(),
        );
        if let ReaderPage::Text {
            markdown: true,
            link,
            ..
        } = &page
        {
            hints.push(Hint::control(focused, "Tab", "link", A::NextLink, 4).grouped());
            if let Some(target) = link {
                hints.push(
                    Hint::control(focused, "Enter", "open", A::Open((*target).clone()), 7)
                        .grouped(),
                );
            }
        }
        if let Some(keys) = map.primary_label(Action::SelectTranscript) {
            hints.push(Hint::control(focused, &keys, "select", A::Select, 4).grouped());
        }
    }
    if focused && matches!(page, ReaderPage::Image) {
        hints.push(Hint::keys(
            [("←", A::Key(plain(Left))), ("→", A::Key(plain(Right)))],
            "tabs",
            3,
        ));
    }
    let (action, label) = match page {
        ReaderPage::Text { link: Some(_), .. } => (A::ClearLink, "clear link"),
        ReaderPage::Text { location: true, .. } => (A::ClearLocation, "clear highlight"),
        _ => (A::Back, "back"),
    };
    hints.push(Hint::control(focused, "Esc", label, action, 9).grouped());
    let body_rows = if matches!(page, ReaderPage::Image) {
        2
    } else {
        1
    };
    Footer::fit_keys(hints, area.width, area.height.saturating_sub(body_rows))
}

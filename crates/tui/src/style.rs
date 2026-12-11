// Modified from OpenAI Codex e03a040551 (Apache-2.0).
//! Shared colors for painted surfaces, active controls and selection.
use crate::terminal_palette::{best_color_for_level, StdoutColorLevel};
use ratatui::style::{Color, Modifier, Style};
use std::sync::LazyLock;

const BLUE_100: (u8, u8, u8) = (164, 205, 251);
const BLUE_200: (u8, u8, u8) = (99, 168, 248);

struct Palette {
    accent: Color,
    session_title: Color,
    selection: Style,
    surface: Style,
    plan: Style,
    rule: Style,
}

static UI: LazyLock<Palette> = LazyLock::new(|| {
    let (level, light) = crate::terminal_palette::ui_color_context();
    Palette::new(level, light)
});

impl Palette {
    fn new(level: StdoutColorLevel, light: bool) -> Self {
        if matches!(level, StdoutColorLevel::Ansi16 | StdoutColorLevel::Unknown) {
            return Self {
                accent: if level == StdoutColorLevel::Ansi16 {
                    Color::Blue
                } else {
                    Color::Reset
                },
                session_title: if level == StdoutColorLevel::Ansi16 {
                    Color::Yellow
                } else {
                    Color::Reset
                },
                selection: Style::default().add_modifier(Modifier::REVERSED),
                surface: Style::default(),
                plan: Style::default(),
                rule: Style::default().dim(),
            };
        }
        let color = |rgb| best_color_for_level(rgb, level);
        let accent = color(if light { (28, 100, 200) } else { BLUE_200 });
        let ink = color(if light { (30, 38, 47) } else { (238, 238, 238) });
        let surface =
            Style::default()
                .fg(ink)
                .bg(color(if light { (245, 247, 250) } else { (44, 48, 54) }));
        Self {
            accent,
            session_title: color(if light {
                (150, 68, 28)
            } else {
                (250, 179, 135)
            }),
            selection: Style::default()
                .bg(color(if light { BLUE_100 } else { BLUE_200 }))
                .fg(color((16, 30, 49))),
            surface,
            plan: surface.bg(color(if light { (229, 239, 252) } else { (38, 51, 66) })),
            rule: Style::default().fg(color(if light {
                (140, 151, 165)
            } else {
                (101, 114, 129)
            })),
        }
    }
}

pub(crate) fn section_tab_style(selected: bool) -> Style {
    if selected {
        UI.selection.bold()
    } else {
        Style::default().dim()
    }
}
pub fn user_message_style() -> Style {
    UI.surface
}
pub fn proposed_plan_style() -> Style {
    UI.plan
}
pub(crate) fn selection_style() -> Style {
    UI.selection
}
pub(crate) fn accent_color() -> Color {
    UI.accent
}
pub(crate) fn table_separator_style() -> Style {
    UI.rule
}

#[cfg(test)]
mod tests;

pub(crate) fn session_title_color() -> Color {
    UI.session_title
}

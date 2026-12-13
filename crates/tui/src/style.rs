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

pub(crate) fn session_title_color() -> Color {
    UI.session_title
}

/// Terminal UI controls use the terminal's depth and background hint. These
/// reference surfaces don't require another OSC query during startup.
pub(crate) struct WorkspaceStyles {
    pub(crate) secondary: Style,
    pub(crate) tab: Style,
    pub(crate) quiet: Style,
    pub(crate) hover: Style,
    pub(crate) row_hover: Style,
    pub(crate) selected_hover: Style,
    pub(crate) inactive_hover: Style,
    level: StdoutColorLevel,
    background: Color,
}

pub(crate) fn workspace() -> &'static WorkspaceStyles {
    static STYLES: LazyLock<WorkspaceStyles> = LazyLock::new(|| {
        let (depth, light) = crate::terminal_palette::ui_color_context();
        WorkspaceStyles::new(depth, light)
    });
    &STYLES
}

impl WorkspaceStyles {
    fn new(level: StdoutColorLevel, light: bool) -> Self {
        use crate::color::{blend, readable_color_on};
        use crate::terminal_palette::{rgb_color, xterm_color};

        let selection = Palette::new(level, light).selection;
        if matches!(level, StdoutColorLevel::Unknown | StdoutColorLevel::Ansi16) {
            let secondary = Style::new().dim();
            let hover = Style::new().underlined();
            return Self {
                secondary,
                tab: secondary,
                quiet: Style::new().bold(),
                hover,
                row_hover: hover,
                selected_hover: selection.underlined(),
                inactive_hover: hover.bold(),
                level,
                background: Color::Reset,
            };
        }
        let (foreground, base, tint, strength) = if light {
            ((80, 80, 106), (238, 241, 246), (0, 0, 0), 0.04)
        } else {
            ((224, 224, 224), (20, 20, 20), (255, 255, 255), 0.12)
        };
        let color = |rgb| best_color_for_level(rgb, level);
        let background = color(base);
        let surface = |fg, bg| {
            let fill = color(bg);
            Style::new()
                .fg(readable_color_on(rgb_color(fg), Some(fill), level))
                .bg(fill)
                .not_bold()
                .not_dim()
                .not_reversed()
                .not_underlined()
        };
        let shade = |bg| blend(tint, bg, strength);
        let highlight = |style: Style| {
            let current = match style.bg {
                Some(Color::Rgb(r, g, b)) => (r, g, b),
                Some(Color::Indexed(i)) => xterm_color(i),
                _ => base,
            };
            let fill = color(shade(shade(current)));
            if Some(fill) == style.bg {
                return style.underlined();
            }
            style.bg(fill).fg(readable_color_on(
                style.fg.unwrap_or(rgb_color(foreground)),
                Some(fill),
                level,
            ))
        };
        let secondary = surface(blend(foreground, base, 0.60), base).bg(Color::Reset);
        let tab = surface(blend(foreground, base, 0.60), shade(base));
        let quiet = surface(blend(foreground, base, 0.66), blend(shade(base), base, 0.4));
        let hover = highlight(Style::new().not_dim().not_underlined().not_reversed());
        Self {
            secondary,
            tab,
            quiet,
            hover,
            row_hover: highlight(quiet),
            selected_hover: highlight(selection),
            inactive_hover: highlight(hover),
            level,
            background,
        }
    }

    pub(crate) fn conversation_title(
        &self,
        id: hanafubuki_agent_session_types::AgentSessionId,
        style: Style,
    ) -> Style {
        use crate::render::highlight::{foreground_for_scopes, syntax_theme_revision};
        use std::cell::RefCell;
        if self.background == Color::Reset {
            return style;
        }
        thread_local! {
            static COLORS:RefCell<Option<(u64,Vec<Color>)>>=const{RefCell::new(None)};
        }
        COLORS.with_borrow_mut(|cache| {
            let revision = syntax_theme_revision();
            if cache.as_ref().is_none_or(|(old, _)| *old != revision) {
                let mut colors = Vec::new();
                for scope in [
                    "entity.name.function",
                    "string",
                    "constant.numeric",
                    "keyword",
                    "entity.name.type",
                    "variable.parameter",
                ] {
                    if let Some(c @ (Color::Rgb(..) | Color::Indexed(16..))) =
                        foreground_for_scopes(&[scope])
                    {
                        if !colors.contains(&c) {
                            colors.push(c);
                        }
                    }
                }
                *cache = Some((revision, colors));
            }
            let colors = &cache.as_ref().unwrap().1;
            let Some(fg) = colors.get((id.value() % colors.len().max(1) as u64) as usize) else {
                return style;
            };
            let bg = style
                .bg
                .filter(|c| *c != Color::Reset)
                .unwrap_or(self.background);
            style.fg(crate::color::readable_color_on(*fg, Some(bg), self.level))
        })
    }
}

#[cfg(test)]
mod tests;

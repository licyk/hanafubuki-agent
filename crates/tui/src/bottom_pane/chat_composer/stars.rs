// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Style};
use unicode_width::UnicodeWidthStr;

use super::{ActivePopup, ChatComposer, FooterMode};
use crate::app_event::AppEvent;
use crate::color::blend;
use crate::style::user_message_style;
use crate::terminal_palette::{nearest_xterm_color, rgb_color, xterm_color};

const FRAME_TICK: Duration = Duration::from_millis(150);
const DOTS: [&str; 8] = ["⠁", "⠂", "⠄", "⠈", "⠐", "⠠", "⡀", "⢀"];
static PALETTE: LazyLock<Option<StarPalette>> =
    LazyLock::new(|| StarPalette::new(user_message_style()));
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

enum StarPalette {
    TrueColor {
        ink: (u8, u8, u8),
        background: (u8, u8, u8),
    },
    Indexed([Color; 32]),
}

impl StarPalette {
    fn new(style: Style) -> Option<Self> {
        match (style.fg?, style.bg?) {
            (Color::Rgb(r, g, b), Color::Rgb(br, bg, bb)) => Some(Self::TrueColor {
                ink: (r, g, b),
                background: (br, bg, bb),
            }),
            (Color::Indexed(fg), Color::Indexed(bg)) => {
                // Quantize once for the composer surface, outside the frame loop.
                Some(Self::Indexed(std::array::from_fn(|i| {
                    nearest_xterm_color(blend(
                        xterm_color(fg),
                        xterm_color(bg),
                        i as f32 / 31.0 * 0.55,
                    ))
                })))
            }
            _ => None,
        }
    }

    fn color(&self, brightness: f32) -> Color {
        match self {
            Self::TrueColor { ink, background } => rgb_color(blend(*ink, *background, brightness)),
            Self::Indexed(colors) => colors[(brightness / 0.55 * 31.0).round() as usize],
        }
    }
}

impl ChatComposer {
    pub(super) fn render_stars(
        &self,
        area: Rect,
        textarea: Rect,
        cursor: Option<(u16, u16)>,
        buf: &mut Buffer,
    ) {
        if !self.composer_stars
            || !self.has_focus
            || self.is_in_paste_burst()
            || !matches!(self.active_popup, ActivePopup::None)
            || self.history_search_active()
            || self.external_editor_open
            || self.footer_mode() == FooterMode::ShortcutOverlay
        {
            return;
        }
        let Some(palette) = PALETTE.as_ref() else {
            return;
        };
        let protected = Rect::new(
            textarea.x,
            textarea.y,
            self.placeholder_text
                .width()
                .min(usize::from(textarea.width)) as u16,
            1,
        );
        paint(area, cursor, protected, START.elapsed(), palette, buf);
        self.app_event_tx
            .send(AppEvent::ScheduleFrame(Instant::now() + FRAME_TICK));
    }
}

fn paint(
    area: Rect,
    cursor: Option<(u16, u16)>,
    protected: Rect,
    elapsed: Duration,
    palette: &StarPalette,
    buf: &mut Buffer,
) {
    let time = elapsed.as_secs_f32();
    for y in area.y..area.bottom() {
        let mut occupied_until = area.x;
        for x in area.x..area.right() {
            let cell = &buf[(x, y)];
            if x < occupied_until {
                continue;
            }
            if cell.symbol() != " " {
                occupied_until = x.saturating_add(cell.symbol().width() as u16);
                continue;
            }
            if cursor == Some((x, y))
                || protected.contains(Position::new(x, y))
                || !cell.modifier.is_empty()
                || cell.diff_option != CellDiffOption::None
            {
                continue;
            }
            let mut hash = u64::from(y - area.y) * 65537 + u64::from(x - area.x);
            hash = (hash ^ (hash >> 16)).wrapping_mul(0x45d9f3b);
            hash = (hash ^ (hash >> 16)).wrapping_mul(0x45d9f3b);
            hash ^= hash >> 16;
            if !hash.is_multiple_of(5) {
                continue;
            }
            let phase =
                (time / (4.0 + (hash % 31) as f32 / 10.0) + (hash % 997) as f32 / 997.0).fract();
            let brightness = (phase * std::f32::consts::PI).sin().powi(12) * 0.55;
            if brightness >= 0.04 {
                buf[(x, y)]
                    .set_symbol(DOTS[(hash / 161 % 8) as usize])
                    .set_fg(palette.color(brightness));
            }
        }
    }
}

#[cfg(test)]
mod tests;

// Modified from OpenAI Codex e03a040551 (Apache-2.0).
// The heading sweep follows codex-rs/tui/src/summary_shimmer.rs.

use ratatui::style::Color;
use std::sync::LazyLock;
use std::time::Duration;
use std::time::Instant;

use icu_properties::{props::BidiClass, CodePointMapData};
use ratatui::style::{Style, Stylize};
use ratatui::text::Span;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::terminal_palette::{indexed_color, rgb_color, StdoutColorLevel};

pub(crate) const FRAME_INTERVAL: Duration = Duration::from_millis(32);
const START_DELAY: Duration = Duration::from_millis(600);

#[derive(Clone, Copy)]
struct Palette {
    depth: StdoutColorLevel,
    light_background: bool,
}

static PALETTE: LazyLock<Palette> = LazyLock::new(|| {
    let (depth, light_background) = crate::terminal_palette::ui_color_context();
    Palette {
        depth,
        light_background,
    }
});

impl Palette {
    fn bullet(self, elapsed: Duration) -> Span<'static> {
        Span::styled("•", self.style(pulse(elapsed)))
    }

    fn style(self, intensity: f64) -> Style {
        let peak = if self.light_background { 16.0 } else { 240.0 };
        let gray = (128.0 + (peak - 128.0) * intensity).round() as u8;
        match self.depth {
            StdoutColorLevel::TrueColor => Style::default().fg(rgb_color((gray, gray, gray))),
            // xterm's gray ramp starts at 8 and increases by 10 per entry.
            StdoutColorLevel::Ansi256 => {
                Style::default().fg(indexed_color(232 + (gray - 8 + 5) / 10))
            }
            StdoutColorLevel::Ansi16 | StdoutColorLevel::Unknown => Style::default().dim(),
        }
    }
}

fn pulse(elapsed: Duration) -> f64 {
    let phase = (elapsed.as_secs_f64() % 1.2) / 1.2;
    0.5 + 0.5 * (phase * std::f64::consts::TAU).cos()
}

pub(crate) fn supports_color_pulse() -> bool {
    matches!(
        PALETTE.depth,
        StdoutColorLevel::TrueColor | StdoutColorLevel::Ansi256
    )
}

fn pulsing_color(elapsed: Duration, color: (u8, u8, u8)) -> ratatui::style::Color {
    let background = if PALETTE.light_background {
        (255, 255, 255)
    } else {
        (0, 0, 0)
    };
    let color = crate::color::blend(color, background, 0.55 + 0.45 * pulse(elapsed) as f32);
    crate::terminal_palette::best_color_for_level(color, PALETTE.depth)
}

/// A colored activity marker in a list shares the pulse phase with its
/// neighbors. Keep the terminal's named colors when it has no color ramp.
pub(crate) fn running_dot(color: Color) -> Span<'static> {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    "●".fg(status_color(START.elapsed(), color))
}

pub(crate) fn status_color(elapsed: Duration, color: Color) -> Color {
    if !supports_color_pulse() {
        return color;
    }
    let rgb = match color {
        Color::Green => (73, 190, 120),
        Color::Yellow => (236, 178, 63),
        Color::Indexed(index) => crate::terminal_palette::xterm_color(index),
        Color::Rgb(r, g, b) => (r, g, b),
        _ => return color,
    };
    pulsing_color(elapsed, rgb)
}

pub(crate) fn pulsing_bullet(elapsed: Duration) -> Span<'static> {
    PALETTE.bullet(elapsed)
}

pub(crate) fn shimmer_spans(text: &str, elapsed: Duration, columns: usize) -> Vec<Span<'static>> {
    sweep(text, elapsed, columns, *PALETTE)
}

fn sweep(text: &str, elapsed: Duration, columns: usize, palette: Palette) -> Vec<Span<'static>> {
    let bidi = CodePointMapData::<BidiClass>::new();
    if matches!(
        palette.depth,
        StdoutColorLevel::Ansi16 | StdoutColorLevel::Unknown
    ) || text.chars().any(|ch| {
        matches!(
            bidi.get(ch),
            BidiClass::RightToLeft | BidiClass::ArabicLetter | BidiClass::ArabicNumber
        )
    }) {
        return vec![text.to_owned().dim()];
    }

    let width = text.width().min(columns) as f64;
    let half_width = (width * 0.25).max(3.0);
    let travel = (1.75 * width).max(width + 2.0 * half_width);
    let seconds = elapsed.saturating_sub(START_DELAY).as_secs_f64();
    let position = (seconds % 4.0).min(1.0) * travel - half_width;
    let mut column = 0.0;
    text.graphemes(true)
        .map(|glyph| {
            let width = glyph.width() as f64;
            let center = column + width / 2.0;
            column += width;
            let distance = ((center - position).abs() / half_width).min(1.0);
            let intensity = 0.5 * (1.0 + (std::f64::consts::PI * distance).cos());
            Span::styled(glyph.to_owned(), palette.style(intensity))
        })
        .collect()
}

/// Repaint only the displayed clock when a color fade cannot be seen.
pub(crate) fn refresh_interval(animations: bool, clock: Duration) -> Duration {
    if animations && supports_color_pulse() {
        FRAME_INTERVAL
    } else {
        clock
    }
}

/// A transcript header counts in tenths. Its cached layout must not
/// outlive a frame of the fade, even between two clock changes.
pub(crate) fn live_interval() -> Duration {
    refresh_interval(true, Duration::from_millis(100))
}

pub(crate) fn live_tick(elapsed: Duration) -> u64 {
    (elapsed.as_millis() / live_interval().as_millis()) as u64
}

#[cfg(test)]
mod tests;

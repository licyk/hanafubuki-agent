// Modified from OpenAI Codex e03a040551 (Apache-2.0).
// The heading sweep follows codex-rs/tui/src/summary_shimmer.rs.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use icu_properties::{props::BidiClass, CodePointMapData};
use ratatui::style::{Style, Stylize};
use ratatui::text::Span;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::color::is_light;
use crate::terminal_palette::{
    indexed_color, rgb_color, stdout_color_level, xterm_color, StdoutColorLevel,
};

pub(crate) const FRAME_INTERVAL: Duration = Duration::from_millis(32);
const START_DELAY: Duration = Duration::from_millis(600);

#[derive(Clone, Copy)]
struct Palette {
    depth: StdoutColorLevel,
    light_background: bool,
}

static PALETTE: LazyLock<Palette> = LazyLock::new(|| {
    let mut depth = stdout_color_level();
    // Windows Terminal supports RGB even when it supplies no COLORTERM.
    if std::env::var_os("WT_SESSION").is_some()
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var_os("FORCE_COLOR").is_none()
    {
        depth = StdoutColorLevel::TrueColor;
    }
    // The Agent doesn't probe OSC 11. Use the terminal's background hint
    // when available, otherwise the default dark-background ramp.
    let background = std::env::var("COLORFGBG")
        .ok()
        .and_then(|value| value.rsplit(';').next()?.parse::<u8>().ok());
    let light_background = match background {
        Some(index @ 16..) => is_light(xterm_color(index)),
        Some(7 | 11 | 15) => true,
        _ => false,
    };
    Palette {
        depth,
        light_background,
    }
});

impl Palette {
    fn bullet(self, elapsed: Duration) -> Span<'static> {
        // Keep the previous 600 ms half-period, fading a single glyph both ways.
        let phase = (elapsed.as_secs_f64() % 1.2) / 1.2;
        Span::styled(
            "•",
            self.style(0.5 + 0.5 * (phase * std::f64::consts::TAU).cos()),
        )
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

/// The low-frequency indicator used by tool calls and loading views.
pub(crate) fn spinner(start_time: Option<Instant>, animations_enabled: bool) -> Span<'static> {
    if !animations_enabled {
        return "•".dim();
    }
    let elapsed = start_time.map(|st| st.elapsed()).unwrap_or_default();
    if (elapsed.as_millis() / 600).is_multiple_of(2) {
        "•".into()
    } else {
        "◦".dim()
    }
}

#[cfg(test)]
mod tests;

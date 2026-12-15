// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::*;
use crate::terminal_palette::xterm_color;
use ratatui::style::Color;

fn gray(span: &Span<'_>) -> u8 {
    let Some(Color::Rgb(r, g, b)) = span.style.fg else {
        panic!("expected an RGB span: {span:?}")
    };
    assert_eq!((g, b), (r, r));
    r
}

#[test]
fn working_sweeps_through_overlapping_cells_and_rests_between_passes() {
    for light_background in [false, true] {
        let palette = Palette {
            depth: StdoutColorLevel::TrueColor,
            light_background,
        };
        let frame = |ms| {
            sweep("Working", Duration::from_millis(ms), 7, palette)
                .iter()
                .map(gray)
                .collect::<Vec<_>>()
        };
        assert_eq!(frame(600), [128; 7]);
        assert_eq!(frame(3600), [128; 7]);
        let peak = if light_background { 16 } else { 240 };
        let middle = frame(1100);
        assert_eq!(middle[3], peak);
        assert_eq!(middle[2], middle[4]);
        assert!(middle[2].abs_diff(128) > 60);
        assert_eq!(middle, frame(5100));
        let mut previous = frame(0);
        for ms in (32..5600).step_by(32) {
            let current = frame(ms);
            // The steepest point of this 3-column cosine band at 13 columns/s.
            assert!(current
                .iter()
                .zip(previous)
                .all(|(a, b)| a.abs_diff(b) <= 25));
            previous = current;
        }
    }
}

#[test]
fn the_bullet_keeps_its_shape_through_the_fade_in_both_color_depths() {
    for depth in [StdoutColorLevel::TrueColor, StdoutColorLevel::Ansi256] {
        let palette = Palette {
            depth,
            light_background: false,
        };
        let level = |ms| {
            let dot = palette.bullet(Duration::from_millis(ms));
            assert_eq!(dot.content, "•");
            match dot.style.fg {
                Some(Color::Indexed(index)) => xterm_color(index).0,
                _ => gray(&dot),
            }
        };
        assert!(level(0) > level(160) && level(160) > level(320) && level(320) > level(600));
        assert_eq!(level(320), level(880));
        assert_eq!(level(0), level(1200));
    }
}

#[test]
fn wide_and_combining_glyphs_stay_whole_and_bidi_titles_stay_together() {
    let palette = Palette {
        depth: StdoutColorLevel::TrueColor,
        light_background: false,
    };
    let elapsed = Duration::from_millis(1100);
    let spans = sweep("界e\u{301}🧑‍💻", elapsed, 5, palette);
    assert_eq!(
        spans.iter().map(|s| s.content.as_ref()).collect::<Vec<_>>(),
        ["界", "e\u{301}", "🧑‍💻"]
    );
    assert_eq!(gray(&spans[1]), 240);
    for text in ["Checking שלום", "Checking ١٢"] {
        assert_eq!(sweep(text, elapsed, 20, palette), [text.to_owned().dim()]);
    }
}

#[test]
fn unsupported_color_and_disabled_animation_leave_only_the_clock() {
    for depth in [StdoutColorLevel::Ansi16, StdoutColorLevel::Unknown] {
        let palette = Palette {
            depth,
            light_background: false,
        };
        assert_eq!(
            palette.bullet(Duration::ZERO),
            palette.bullet(Duration::from_millis(550))
        );
        assert_eq!(palette.bullet(Duration::ZERO).width(), 1);
    }
    assert_eq!(
        refresh_interval(false, Duration::from_secs(1)),
        Duration::from_secs(1)
    );
    let frame = live_interval();
    assert_eq!(live_tick(frame - Duration::from_millis(1)), 0);
    assert_eq!(live_tick(frame), 1);
}

//! The line a view shows while it waits for something that can take
//! seconds: the running bullet, what it waits for, and from the first
//! second on how long it has waited (`• Listing models… · 3s`).

use std::time::{Duration, Instant};

use ratatui::style::Stylize;
use ratatui::text::Line;

use crate::shimmer::{pulsing_bullet, refresh_interval};
use crate::status_indicator_widget::fmt_elapsed_compact;
use crate::tui::FrameRequester;

pub(crate) struct LoadingLine {
    frames: FrameRequester,
    animations: bool,
    start: Instant,
}

impl LoadingLine {
    pub(crate) fn new(frames: FrameRequester, animations: bool) -> Self {
        Self {
            frames,
            animations,
            start: Instant::now(),
        }
    }

    /// Still, for a snapshot: a dim bullet, and its start an hour ahead, so
    /// the count stays under a second however slowly the test runs.
    #[cfg(test)]
    pub(crate) fn still() -> Self {
        Self {
            frames: FrameRequester::test_dummy(),
            animations: false,
            start: Instant::now() + Duration::from_secs(3600),
        }
    }

    /// Counts from now again.
    pub(crate) fn restart(&mut self) {
        self.start = Instant::now();
    }

    /// The line saying `text`; drawing it asks for the next frame, so the
    /// line moves while it is drawn and nothing is asked once it is not.
    pub(crate) fn line(&self, text: &str) -> Line<'static> {
        let elapsed = self.start.elapsed();
        self.frames
            .schedule_frame_in(refresh_interval(self.animations, Duration::from_secs(1)));
        let mut spans = vec![
            if self.animations {
                pulsing_bullet(elapsed)
            } else {
                "•".dim()
            },
            " ".into(),
            text.to_string().into(),
        ];
        if elapsed.as_secs() > 0 {
            spans.push(format!(" · {}", fmt_elapsed_compact(elapsed.as_secs())).dim());
        }
        Line::from(spans)
    }
}

#[cfg(test)]
mod tests;

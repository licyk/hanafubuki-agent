use super::super::{
    output::State,
    status::{elapsed, Status},
    Tasks,
};
use super::clip;
use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::Widget,
};

impl Tasks {
    pub(super) fn render_output(&mut self, area: Rect, buf: &mut Buffer, now: u128) {
        let footer = self.footer(area);
        let notice = self.notice();
        let Some(output) = &mut self.output else {
            return;
        };
        let [title, status, command, message, gap, body, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(u16::from(area.height >= 8)),
            Constraint::Length(u16::from(notice.is_some())),
            Constraint::Length(u16::from(output.text.gap)),
            Constraint::Min(1),
            Constraint::Length(footer.height()),
        ])
        .areas(area);
        let width = usize::from(area.width);
        let id = output.target.execution_id;
        let heading = format!("Background tasks › Terminals › #{id}");
        let heading = if heading.chars().count() <= width {
            heading
        } else {
            format!("Terminal #{id}")
        };
        Line::from(heading.bold()).render(title, buf);
        let following = if matches!(output.state, State::Live) {
            if output.text.following() {
                if width < 40 {
                    "Following"
                } else {
                    "Following output"
                }
            } else {
                "Paused"
            }
        } else {
            ""
        };
        self.screen.active = matches!(output.state, State::Live);
        let state = match &output.state {
            State::Loading => Line::from("Reading output…".dim()),
            State::Live => Line::from(vec![
                Status::Running.dot(now),
                Span::raw(format!(
                    " Running · {}",
                    elapsed(now.saturating_sub(output.started))
                )),
            ]),
            State::Ended(code) => Line::from(match code {
                Some(0) => "Output ended · exit 0".green(),
                Some(code) => format!("Output ended · exit {code}").red(),
                None => "Output ended".dim(),
            }),
            State::Released => Line::from("Output ended · terminal released".dim()),
            State::Failed(error) => Line::from(format!("Read failed · {error}").red()),
        };
        let reserved = if following.is_empty() {
            0
        } else {
            following.len() + 1
        };
        clip(state, width.saturating_sub(reserved)).render(status, buf);
        Line::from(following.dim())
            .right_aligned()
            .render(status, buf);
        clip(
            Line::from(format!("$ {}", output.command.lines().next().unwrap_or_default()).dim()),
            width,
        )
        .render(command, buf);
        if let Some(notice) = notice {
            clip(notice, width).render(message, buf);
        }
        if output.text.gap {
            clip(Line::from("… Earlier output unavailable".yellow()), width).render(gap, buf);
        }
        self.screen.body = body;
        self.screen.details = body;
        output.text.reflow(body.width);
        for (rect, text) in body.rows().zip(output.text.rows(usize::from(body.height))) {
            Line::from(text).render(rect, buf);
        }
        self.screen.details = self.motion.output.reveal(body, buf);
        self.screen.hits.extend(footer.paint(keys, buf));
    }
}

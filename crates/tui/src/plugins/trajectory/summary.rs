use super::*;
use crate::style::{accent_color, session_title_color};
use hanafubuki_agent_foundation::terminal_text::render_plain_text;
use hanafubuki_agent_session_types::trajectory::{
    CompactionInfo, HistoricalTiming, RequestDifference, RequestSample,
};
use ratatui::{style::Stylize, text::Line};

pub(super) fn clean(text: &str) -> String {
    render_plain_text(text.as_bytes()).replace(['\r', '\n', '\t'], " ")
}

pub(super) fn number(value: Option<u64>) -> String {
    value
        .map(|n| n.to_string())
        .unwrap_or_else(|| "—".to_string())
}

fn signed(value: Option<i64>) -> String {
    value
        .map(|n| format!("{n:+}"))
        .unwrap_or_else(|| "—".to_string())
}

pub(super) fn input(sample: &RequestSample) -> String {
    if let Some(usage) = sample.reported {
        usage.input.to_string()
    } else if let Some(value) = sample.estimated_input {
        format!("≈{value}")
    } else {
        "—".into()
    }
}

pub(super) fn duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", ms as f64 / 1000.)
    }
}

fn elapsed_label(row: &TrajectoryRow) -> &'static str {
    match row.historical_timing {
        Some(HistoricalTiming::Activity) => "Activity span",
        Some(HistoricalTiming::Command) => "Command time",
        Some(HistoricalTiming::Compaction) => "Compaction span",
        _ => "Elapsed",
    }
}

pub(super) fn elapsed(row: &TrajectoryRow) -> Option<String> {
    let value = duration(row.elapsed_ms?);
    Some(if row.historical_timing.is_some() {
        format!("{} {value}", elapsed_label(row))
    } else {
        value
    })
}

pub(super) fn clock(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%H:%M:%S%.3f")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

fn metric(label: &str, value: impl ToString) -> Line<'static> {
    Line::from(vec![
        format!("{label:<16} ").dim(),
        value.to_string().into(),
    ])
}
fn heading(name: &'static str) -> Line<'static> {
    Line::from(name.fg(session_title_color()).bold())
}

pub(super) fn short(row: &TrajectoryRow) -> Line<'static> {
    let mut line = Line::from(clean(&row.label).bold());
    if let Some(request) = row.request.as_deref() {
        line.push_span(format!("  {} in", input(request)).fg(accent_color()));
        line.push_span(format!(" / {}", number(request.capacity)).dim());
        if let Some(diff) = &row.difference {
            if diff.reset {
                line.push_span("  new baseline".yellow());
            } else if let Some(delta) = diff.reported {
                line.push_span(format!("  {delta:+}"));
            } else if let Some(delta) = diff.estimated {
                line.push_span(format!("  ≈{delta:+}"));
            }
        }
        line.push_span(format!("  {}", clean(&request.model)).dim());
    } else if let Some(info) = row.compaction.as_deref() {
        if let Some(decision) = info.decision {
            line.push_span(format!(
                "  {:?}  {} / {}",
                decision.source,
                number(decision.active),
                number(decision.threshold)
            ));
        }
        line.push_span(format!("  {}", clean(&info.model)).dim());
    } else {
        if let Some(status) = display_status(row).filter(|_| row.kind != RowKind::TurnEnd) {
            line.push_span(format!("  {status:?}").fg(accent_color()));
        }
        if let Some(id) = row.terminal_id {
            line.push_span(format!("  terminal {id}"));
        }
        if let Some(code) = row.terminal_exit_code {
            let exit = format!("  exit {code}");
            line.push_span(if code == 0 { exit.dim() } else { exit.red() });
        }
        if let Some(id) = row.child_session {
            line.push_span(format!("  agent {id}"));
        }
        if let Some(time) = elapsed(row) {
            line.push_span(format!("  {time}").dim());
        }
        if !row.preview.is_empty() {
            line.push_span(format!("  {}", clean(&row.preview)).dim());
        }
    }
    line
}

pub(super) fn overview(row: &TrajectoryRow, width: u16) -> Vec<Line<'static>> {
    let mut out = vec![short(row)];
    if let Some(turn) = row.turn {
        let mut label = format!("Turn {}", turn.value());
        if let Some(step) = row.step {
            label.push_str(&format!(" · Step {step}"))
        }
        if let Some(attempt) = row.request.as_ref().and_then(|s| s.attempt) {
            label.push_str(&format!(" · attempt {attempt}"))
        }
        if let Some(status) = display_status(row) {
            label.push_str(&format!(" · {status:?}"))
        }
        out.push(Line::from(label).dim());
    }
    if let Some(request) = row.request.as_deref() {
        request_metrics(request, row.difference.as_ref(), width, &mut out);
    }
    if let Some(info) = row.compaction.as_deref() {
        compaction_metrics(info, &mut out);
    }
    if let Some(call_id) = &row.call_id {
        out.push(metric("Call", clean(call_id)));
    }
    if let Some(provider) = &row.provider {
        out.push(metric("Tool provider", clean(provider)));
    }
    if let Some(tool) = &row.tool {
        out.push(metric("Commit wait", duration(tool.commit_wait_ms)));
    }
    if let Some(ms) = row.started_ms {
        out.push(metric("Started", clock(ms)));
    }
    if let Some(ms) = row.elapsed_ms {
        out.push(metric(elapsed_label(row), duration(ms)));
    }
    if let Some(ms) = row.timing.turn_working_millis {
        out.push(metric("Turn work", duration(ms)));
    }
    if let Some(ms) = row.timing.turn_thought_millis {
        out.push(metric("Turn thought", duration(ms)));
    }
    if !row.images.is_empty() {
        out.push(metric("Attachments", row.images.len()));
    }
    if row.truncated {
        out.push(Line::from("Output truncated by the tool").yellow())
    }
    out
}

fn request_metrics(
    r: &RequestSample,
    diff: Option<&RequestDifference>,
    width: u16,
    out: &mut Vec<Line<'static>>,
) {
    out.push(metric("Provider", clean(&r.provider)));
    out.push(metric("Model", clean(&r.model)));
    let mut window = format!("#{} · {} tokens", r.window.value(), number(r.capacity));
    if let Some((active, capacity)) = r.input().zip(r.capacity).filter(|(_, c)| *c > 0) {
        window.push_str(&format!(
            " · {:.1}%",
            100. * active as f64 / capacity as f64
        ));
    }
    out.push(metric("Window", window));
    if let Some(reason) = r.failure {
        out.push(metric("Failure", format!("{reason:?}")).red());
    }
    if let Some(retry) = r.retry {
        out.push(metric(
            "Retry of",
            format!(
                "step {}.{} · {:?} · waited {}",
                retry.step,
                retry.attempt,
                retry.reason,
                duration(retry.wait_ms)
            ),
        ));
        if let Some(offset) = retry.step_offset_ms {
            if let Some(first) = r.first_output_ms {
                out.push(metric(
                    "Step to first output",
                    duration(offset.saturating_add(first)),
                ));
            }
            if let Some(elapsed) = r.elapsed_ms {
                out.push(metric(
                    "Step incl. retries",
                    duration(offset.saturating_add(elapsed)),
                ));
            }
        }
    }
    out.push(heading("This request · tokens"));
    let counts = |input, output| format!("{} in · {} out", number(input), number(output));
    out.push(metric(
        "Reported",
        counts(r.reported.map(|u| u.input), r.reported.map(|u| u.output)),
    ));
    out.push(metric(
        "Estimated",
        counts(r.estimated_input, r.estimated_output),
    ));
    out.push(metric(
        "Cache read/write",
        format!(
            "{} / {}",
            number(r.reported.and_then(|u| u.cache_read)),
            number(r.reported.and_then(|u| u.cache_write))
        ),
    ));
    out.push(metric(
        "Session total",
        counts(r.cumulative_input, r.cumulative_output),
    ));
    if let Some(first) = r.first_output_ms {
        out.push(metric(
            "First output",
            format!("≈{} observed", duration(first)),
        ));
        if let Some(span) = r
            .last_output_ms
            .and_then(|last| last.checked_sub(first))
            .filter(|d| *d > 0)
        {
            out.push(metric("Output span", duration(span)));
            if let Some(tokens) = r.reported.map(|u| u.output).or(r.estimated_output) {
                out.push(metric(
                    "Output rate",
                    format!("≈{:.1} tokens/s", tokens as f64 * 1000. / span as f64),
                ));
            }
        }
    }
    if let Some(diff) = diff {
        if diff.reset {
            out.push(Line::from("New model, route, window or estimator").yellow());
        } else {
            out.push(metric(
                "Input change",
                format!(
                    "{} reported · {} estimated",
                    signed(diff.reported),
                    signed(diff.estimated)
                ),
            ));
        }
    } else {
        out.push(Line::from("No previous request here · d for changes").dim());
    }
    let Some(composition) = &r.composition else {
        out.push(Line::from("Composition not recorded").dim());
        return;
    };
    out.push(heading("Composition · local estimates"));
    let mut groups = r.groups();
    groups.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let max = groups.first().map_or(1, |(_, n)| (*n).max(1));
    let columns = usize::from(width.saturating_sub(36)).min(18);
    for (name, tokens) in groups {
        let delta = diff
            .and_then(|d| d.groups.iter().find(|(n, _)| *n == name))
            .map(|x| x.1);
        if tokens == 0 && delta.is_none() {
            continue;
        }
        let bars = (u128::from(tokens) * columns as u128 / u128::from(max)) as usize;
        let mut line = Line::from(format!("{tokens:>6}  "));
        if columns > 0 {
            line.push_span("▰".repeat(bars).fg(accent_color()));
            line.push_span(format!("{} ", "·".repeat(columns - bars)).dim());
        }
        line.push_span(clean(&name));
        if let Some(delta) = delta {
            line.push_span(format!("  {delta:+}").fg(session_title_color()));
        }
        out.push(line);
    }
    if !composition.tools.is_empty() {
        out.push(heading("Tool definitions · local estimates"));
        for tool in &composition.tools {
            out.push(metric(
                &clean(tool.provider_id.as_deref().unwrap_or("Server")),
                format!("{} tools · {}", tool.count, tool.tokens),
            ));
        }
    }
    if let Some(changes) = &r.changes {
        if changes.instructions.is_some() || changes.tools.is_some() {
            out.push(
                Line::from(if changes.baseline {
                    "Instruction and tool baseline"
                } else {
                    "Instructions or tools changed · d for changes"
                })
                .dim(),
            );
        }
        if let Some(call) = changes
            .calls
            .iter()
            .max_by_key(|c| c.after.abs_diff(c.before))
        {
            out.push(metric(
                "Largest call Δ",
                format!(
                    "{} B · {} · g to locate",
                    call.after as i128 - call.before as i128,
                    clean(&call.call_id)
                ),
            ));
        }
    }
}

fn compaction_metrics(info: &CompactionInfo, out: &mut Vec<Line<'static>>) {
    if let Some(id) = info.id {
        out.push(metric("Compaction", id.value()));
    }
    out.push(metric("Provider", clean(&info.provider)));
    out.push(metric("Model", clean(&info.model)));
    out.push(metric(
        "Window",
        format!(
            "#{} · {} tokens",
            info.window.value(),
            number(info.capacity)
        ),
    ));
    if let Some(revision) = info.source_revision {
        out.push(metric("Source revision", revision.value()));
    }
    if let Some(reason) = info.reason {
        out.push(metric("Trigger", format!("{reason:?}")));
    }
    if let Some(mode) = info.implementation {
        out.push(metric("Strategy", format!("{mode:?}")));
    }
    if let Some(d) = info.decision {
        out.push(heading("Decision at the time"));
        out.push(metric("Count source", format!("{:?}", d.source)));
        for (label, value) in [
            ("Preflight", d.estimated),
            ("Active count", d.active),
            ("Threshold", d.threshold),
            ("Background", d.background_threshold),
            ("Output reserve", d.output_reserve),
        ] {
            out.push(metric(label, number(value)));
        }
    }
    if let Some(usage) = info.usage.as_ref() {
        out.push(metric(
            "Summary usage",
            format!(
                "{} in · {} out · {:?}",
                usage.input_tokens, usage.output_tokens, usage.source
            ),
        ));
    }
    if let Some(fold) = &info.fold {
        out.push(metric(
            "Fold",
            format!(
                "tier {} · {} blocks · {} tokens",
                fold.tier, fold.blocks, fold.tokens
            ),
        ));
    }
    if let Some(target) = info.target {
        out.push(metric("Installed", format!("window #{}", target.value())));
        out.push(metric("Next estimate", number(info.next_estimate)));
    }
    out.push(Line::from("d for requests before and after").dim());
}

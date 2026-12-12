use super::{Fact, Facts, TrajectoryReadPort};
use hanafubuki_agent_session_types::trajectory::{
    RowKind, ToolFingerprint, TrajectoryDetailRequest,
};
use hanafubuki_agent_session_types::{
    AgentError, AgentHistorySortDirection, AGENT_TRANSCRIPT_PAGE_SIZE_MAX,
};

/// Only an explicit comparison can walk past the page boundary. Preserve
/// the original visible end and stop at the nearest usable baseline.
pub(super) fn explain(
    reader: &dyn TrajectoryReadPort,
    request: &TrajectoryDetailRequest,
    facts: &Facts,
    index: usize,
) -> Result<String, AgentError> {
    let entry = facts.entries.get(index).ok_or(AgentError::StaleRevision)?;
    if let Some(info) = entry.row.compaction.as_ref() {
        return windows(reader, request, facts, index, info);
    }
    let mut report = Report::new(entry);
    report.visit(&facts.entries[..index]);
    let mut earlier = request.page.clone();
    earlier.history.direction = AgentHistorySortDirection::Descending;
    earlier.history.page_size = AGENT_TRANSCRIPT_PAGE_SIZE_MAX;
    earlier.history.cursor.clone_from(&facts.older);
    earlier.end_ordinal = facts.end;
    while report.needs_earlier() && earlier.history.cursor.is_some() {
        let page = reader.read(&earlier, None)?;
        report.visit(&page.entries);
        earlier.history.cursor = page.older;
    }
    Ok(report.finish())
}

struct Report<'a> {
    entry: &'a Fact,
    previous: bool,
    catalog: Option<&'a [ToolFingerprint]>,
    lines: Vec<String>,
}

impl<'a> Report<'a> {
    fn new(entry: &'a Fact) -> Self {
        let sample = entry.row.request.as_deref();
        let changes = sample.and_then(|s| s.changes.as_ref());
        let mut lines = Vec::new();
        if let Some(changes) = changes {
            if changes.baseline {
                lines.push("First recorded request on this route and window.".into());
            } else if changes.instructions.is_some() {
                lines.push("Instructions changed. Only the fingerprint was retained.".into());
            }
            for change in &changes.calls {
                let kind = if change.output { "result" } else { "input" };
                lines.push(format!(
                    "{} {kind}  {:+} bytes",
                    change.call_id,
                    change.after as i128 - change.before as i128
                ));
            }
        }
        let catalog = changes
            .filter(|c| !c.baseline)
            .and_then(|c| c.tools.as_deref());
        let previous = sample.is_none()
            && !matches!(
                entry.row.kind,
                RowKind::Prompt | RowKind::Skill | RowKind::World
            );
        Self {
            entry,
            previous,
            catalog,
            lines,
        }
    }

    fn needs_earlier(&self) -> bool {
        !self.previous || self.catalog.is_some()
    }

    fn visit(&mut self, entries: &[Fact]) {
        for prior in entries.iter().rev() {
            if !self.needs_earlier() {
                break;
            }
            if let Some(sample) = self.entry.row.request.as_deref() {
                let Some(before) = prior.row.request.as_deref() else {
                    continue;
                };
                if !self.previous {
                    let delta = sample.difference(before);
                    if delta.reset {
                        self.lines
                            .push("Model, route, context window or estimator changed.".into());
                        self.catalog = None;
                    } else {
                        if let Some(n) = delta.reported {
                            self.lines.push(format!("Reported input  {n:+}"));
                        }
                        if let Some(n) = delta.estimated {
                            self.lines.push(format!("Estimated input  {n:+}"));
                        }
                        for (name, n) in delta.groups {
                            self.lines.push(format!("{name}  {n:+} estimated tokens"));
                        }
                    }
                    self.previous = true;
                }
                if let Some(tools) = self.catalog {
                    if let Some(old) = before.changes.as_ref().and_then(|c| c.tools.as_deref()) {
                        compare_tools(&mut self.lines, old, tools);
                        self.catalog = None;
                    } else if before.changes.is_none() {
                        self.catalog = None;
                        self.lines.push("Earlier tool catalog unavailable.".into());
                    }
                }
            } else if prior.row.kind == self.entry.row.kind
                && prior.row.label == self.entry.row.label
            {
                self.previous = true;
                let mut before = prior.input.lines().peekable();
                let mut after = self.entry.input.lines().peekable();
                while before.peek().is_some() && before.peek() == after.peek() {
                    before.next();
                    after.next();
                }
                self.lines.extend(before.map(|s| format!("- {s}")));
                self.lines.extend(after.map(|s| format!("+ {s}")));
            }
        }
    }

    fn finish(mut self) -> String {
        if !self.previous {
            self.lines.push("No earlier comparable record.".into());
        }
        if self.lines.is_empty() {
            self.lines.push("No recorded changes.".into());
        }
        self.lines.join("\n")
    }
}

fn compare_tools(lines: &mut Vec<String>, old: &[ToolFingerprint], new: &[ToolFingerprint]) {
    let same =
        |l: &ToolFingerprint, r: &ToolFingerprint| l.name == r.name && l.namespace == r.namespace;
    for (index, tool) in new.iter().enumerate() {
        match old.iter().enumerate().find(|(_, t)| same(t, tool)) {
            None => lines.push(format!("+ {}", tool.alias)),
            Some((_, previous)) if previous.digest != tool.digest => {
                lines.push(format!("~ {} definition", tool.alias))
            }
            Some((old_index, _)) if index != old_index => lines.push(format!(
                "↕ {}  {} → {}",
                tool.alias,
                old_index + 1,
                index + 1
            )),
            _ => {}
        }
    }
    for tool in old {
        if !new.iter().any(|t| same(t, tool)) {
            lines.push(format!("- {}", tool.alias));
        }
    }
}

fn windows(
    reader: &dyn TrajectoryReadPort,
    request: &TrajectoryDetailRequest,
    facts: &Facts,
    index: usize,
    info: &hanafubuki_agent_session_types::trajectory::CompactionInfo,
) -> Result<String, AgentError> {
    use hanafubuki_agent_session_types::trajectory::{RequestSample, RowStatus};
    let mut lines = Vec::new();
    if let Some(estimate) = info.next_estimate {
        lines.push(format!("Next request estimate  {estimate}"));
    }
    for (title, forward, window) in [
        ("Before", false, Some(info.window)),
        ("After", true, info.target),
    ] {
        let Some(window) = window else { continue };
        let find = |entries: &[Fact]| -> Option<String> {
            let mut requests = entries
                .iter()
                .filter_map(|fact| fact.row.request.as_deref())
                .filter(|sample| {
                    matches!(
                        sample.status,
                        Some(RowStatus::Completed | RowStatus::Incomplete) | None
                    )
                });
            let sample: &RequestSample = if forward {
                requests.next()
            } else {
                requests.next_back()
            }?;
            if sample.window != window {
                return Some(format!("{title}  no recorded request in this window"));
            }
            let input = if let Some(usage) = sample.reported {
                format!("{} reported", usage.input)
            } else if let Some(estimate) = sample.estimated_input {
                format!("{estimate} estimated")
            } else {
                "input unavailable".into()
            };
            Some(format!(
                "{title}  {} · turn {} · step {} · {input}",
                sample.model,
                sample.turn.value(),
                sample.step
            ))
        };
        let mut found = find(if forward {
            &facts.entries[index + 1..]
        } else {
            &facts.entries[..index]
        });
        let mut query = request.page.clone();
        query.end_ordinal = facts.end;
        query.history.page_size = AGENT_TRANSCRIPT_PAGE_SIZE_MAX;
        query.history.direction = if forward {
            AgentHistorySortDirection::Ascending
        } else {
            AgentHistorySortDirection::Descending
        };
        query.history.cursor = if forward {
            facts.newer.clone()
        } else {
            facts.older.clone()
        };
        while found.is_none() && query.history.cursor.is_some() {
            let page = reader.read(&query, None)?;
            found = find(&page.entries);
            query.history.cursor = if forward { page.newer } else { page.older };
        }
        lines.push(found.unwrap_or_else(|| format!("{title}  no recorded request")));
    }
    Ok(lines.join("\n"))
}

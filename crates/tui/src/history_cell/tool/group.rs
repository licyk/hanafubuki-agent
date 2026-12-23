// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Consecutive calls of one kind in a compact entry, after Codex's
//! exploration cell. Expanded, each call keeps its own view.

use hanafubuki_agent_contracts::AgentToolDisplay;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::{counted, frame, wrapped, Extent, ToolCall, LIST_DIRECTORY, READ_FILE, SEARCH_TEXT};
use crate::history_cell::HistoryCell;
use crate::render::line_utils::prefix_lines;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolGroup {
    Exploration,
    Commands,
    Pages,
    Images,
    Skills,
    Mcp,
    Discovery,
    Web,
    Goals,
    Questions,
    Terminals,
    Memory,
    Conversations,
    Context,
}

impl ToolGroup {
    pub(crate) fn for_name(name: &str) -> Option<Self> {
        match name {
            READ_FILE | LIST_DIRECTORY | SEARCH_TEXT => Some(Self::Exploration),
            "view_image" => Some(Self::Images),
            "skills_list" | "skills_read" | "enable_skill" | "disable_skill" => Some(Self::Skills),
            "list_mcp_resources" | "list_mcp_resource_templates" | "read_mcp_resource" => {
                Some(Self::Mcp)
            }
            name if name.starts_with("mcp__") => Some(Self::Mcp),
            // Native Responses search keeps its private name in replayed history.
            "search_tools" | "tool_search" | "list_tools" | "__hanafubuki_native_tool_search" => {
                Some(Self::Discovery)
            }
            "web_search" | "advanced_search" | "multi_search" | "fetch_web_page"
            | "platform_search" | "video_search" | "domain_search" | "weather" | "research"
            | "cache_search" | "free_search_test" => Some(Self::Web),
            "create_goal" | "get_goal" | "update_goal" => Some(Self::Goals),
            "request_user_input" | "request_user_input_async" => Some(Self::Questions),
            "write_stdin" | "resize_execution" => Some(Self::Terminals),
            "memories__list"
            | "memories__search"
            | "memories__read"
            | "memories__add_ad_hoc_note" => Some(Self::Memory),
            "read_thread" => Some(Self::Conversations),
            "decompress" | "search_context" | "new_context" | "acp_status" | "acp_cache"
            | "absorb" | "acp_retrieve" | "acp_rule" => Some(Self::Context),
            _ => None,
        }
    }

    pub(crate) fn for_hint(
        name: &str,
        group: Option<hanafubuki_agent_contracts::extensions::ToolGroupHint>,
    ) -> Option<Self> {
        use hanafubuki_agent_contracts::extensions::ToolGroupHint as Hint;
        if name == "apply_patch" {
            return None;
        }
        match group {
            Some(Hint::Exploration) => Some(Self::Exploration),
            Some(Hint::Commands) => Some(Self::Commands),
            Some(Hint::Pages) => Some(Self::Pages),
            Some(Hint::Web) => Some(Self::Web),
            _ => Self::compact_category(name),
        }
    }

    pub(crate) fn compact_category(name: &str) -> Option<Self> {
        match name {
            "exec_command" => Some(Self::Commands),
            "fetch_web_page" => Some(Self::Pages),
            "enable_skill"
            | "disable_skill"
            | "create_goal"
            | "update_goal"
            | "memories__add_ad_hoc_note"
            | "new_context"
            | "absorb"
            | "acp_rule"
            | "request_user_input"
            | "request_user_input_async" => None,
            name if name.starts_with("mcp__") => None,
            name => Self::for_name(name),
        }
    }

    fn title(self, running: bool, count: usize) -> &'static str {
        match (self, running) {
            (Self::Commands, true) => "Running commands",
            (Self::Commands, false) => "Ran commands",
            (Self::Pages, true) => "Fetching pages",
            (Self::Pages, false) => "Fetched pages",
            (Self::Exploration, true) => "Exploring",
            (Self::Exploration, false) => "Explored",
            (Self::Images, true) if count == 1 => "Viewing image",
            (Self::Images, false) if count == 1 => "Viewed image",
            (Self::Images, true) => "Viewing images",
            (Self::Images, false) => "Viewed images",
            (Self::Skills, true) => "Using skills",
            (Self::Skills, false) => "Used skills",
            (Self::Mcp, true) => "Calling MCP",
            (Self::Mcp, false) => "Called MCP",
            (Self::Discovery, true) => "Discovering tools",
            (Self::Discovery, false) => "Discovered tools",
            (Self::Web, true) => "Searching the web",
            (Self::Web, false) => "Searched the web",
            (Self::Goals, true) => "Managing goal",
            (Self::Goals, false) => "Managed goal",
            (Self::Questions, true) => "Asking user",
            (Self::Questions, false) => "Asked user",
            (Self::Terminals, true) => "Interacting with terminals",
            (Self::Terminals, false) => "Interacted with terminals",
            (Self::Memory, true) => "Using memory",
            (Self::Memory, false) => "Used memory",
            (Self::Conversations, true) => "Reading conversations",
            (Self::Conversations, false) => "Read conversations",
            (Self::Context, true) => "Managing context",
            (Self::Context, false) => "Managed context",
        }
    }
}

pub(super) fn summary(
    group: ToolGroup,
    calls: &[parking_lot::RwLockReadGuard<'_, ToolCall>],
) -> Line<'static> {
    let running = calls.iter().filter(|c| c.is_running()).count();
    let errors = calls.iter().filter(|c| failed(c)).count();
    let mut spans = vec![
        group.title(running > 0, calls.len()).into(),
        format!(" · {}", calls.len()).into(),
    ];
    if running > 0 {
        spans.push(format!(" · {running} running").dim())
    }
    let detached = calls.iter().filter(|c| c.detached).count();
    if detached > 0 {
        spans.push(format!(" · {detached} unknown").dim());
    }
    if errors > 0 {
        spans.push(format!(" · {errors} failed").red())
    }
    if group == ToolGroup::Exploration {
        for (name, label) in [
            (READ_FILE, "read"),
            (LIST_DIRECTORY, "list"),
            (SEARCH_TEXT, "search"),
        ] {
            let count = calls.iter().filter(|call| call.name == name).count();
            if count > 0 {
                spans.push(format!(" · {label} {count}").dim());
            }
        }
    }
    // The newest subject, so the line follows the call that ran last; a
    // call without one (a stdin poll, an unnamed tool) keeps the one before.
    if let Some(subject) = calls
        .iter()
        .rev()
        .find_map(|c| c.subject.as_deref())
        .and_then(|s| s.lines().next())
    {
        spans.push(format!(" · {subject}").dim());
    }
    Line::from(spans)
}

pub(super) fn lines(
    group: ToolGroup,
    calls: &[parking_lot::RwLockReadGuard<'_, ToolCall>],
    width: u16,
    extent: Extent,
) -> Vec<Line<'static>> {
    let body = if extent.expanded {
        calls
            .iter()
            .flat_map(|call| expanded_call(call, extent))
            .collect()
    } else {
        rows(group, calls, extent)
    };
    group_frame(group, calls, body, width)
}

fn group_frame(
    group: ToolGroup,
    calls: &[parking_lot::RwLockReadGuard<'_, ToolCall>],
    body: Vec<Line<'static>>,
    width: u16,
) -> Vec<Line<'static>> {
    let running = calls.iter().find(|call| call.is_running());
    let failed = calls.iter().filter(|call| failed(call)).count();
    let mut title = vec![group.title(running.is_some(), calls.len()).bold()];
    if failed > 0 {
        title.push(format!(" · {failed} failed").red());
    }
    if calls.iter().any(|call| call.detached) {
        title.push(" · status unknown".dim());
    }
    let bullet = match running {
        Some(call) => call.bullet(false),
        None => calls[0].bullet(failed > 0),
    };
    frame(bullet, title, None, body, width)
}

pub(super) fn failed(call: &ToolCall) -> bool {
    call.outcome
        .as_ref()
        .is_some_and(|outcome| outcome.is_error)
        || match call.command_exit_code() {
            Some(code) => code != 0,
            None => call
                .execution
                .as_ref()
                .is_some_and(super::execution::Execution::failed),
        }
}

/// A row per call, consecutive reads that did not fail in one.
fn rows(
    group: ToolGroup,
    calls: &[parking_lot::RwLockReadGuard<'_, ToolCall>],
    view_extent: Extent,
) -> Vec<Line<'static>> {
    let columns = view_extent.columns;
    let mut rows = Vec::new();
    let mut rest = calls;
    while let Some((call, after)) = rest.split_first() {
        let reads = if call.name == READ_FILE && !failed(call) {
            1 + after
                .iter()
                .take_while(|next| next.name == READ_FILE && !failed(next))
                .count()
        } else {
            1
        };
        let (run, after) = rest.split_at(reads);
        rest = after;
        let mut subjects: Vec<String> = Vec::new();
        for call in run {
            let subject = call.subject_or("");
            if !subject.is_empty() && !subjects.contains(&subject) {
                subjects.push(subject);
            }
        }
        let verb = match call
            .outcome
            .as_ref()
            .and_then(|outcome| outcome.display.as_ref())
        {
            Some(AgentToolDisplay::Command { command, .. }) if call.name == "write_stdin" => {
                if command.is_empty() {
                    "Wait for"
                } else {
                    "Send input to"
                }
                .to_string()
            }
            _ => verb(&call.name),
        };
        let mut row = vec![verb.clone().cyan()];
        if !subjects.is_empty() {
            row.push(if group == ToolGroup::Mcp { ": " } else { " " }.into());
            row.push(subjects.join(", ").into());
        }
        if reads == 1 {
            row.extend(extent(call));
            if call.detached {
                row.push(" (status unknown)".dim());
            } else if group != ToolGroup::Exploration && call.is_running() {
                row.push(" (running)".dim());
            }
        }
        rows.extend(wrapped(
            Line::from(row),
            columns,
            " ".repeat(if group == ToolGroup::Exploration {
                verb.width() + 1
            } else {
                2
            }),
        ));
        if group != ToolGroup::Exploration
            && (failed(call) || matches!(group, ToolGroup::Questions | ToolGroup::Goals))
        {
            rows.extend(prefix_lines(
                call.view(view_extent.nested()).preview,
                "  ".into(),
                "  ".into(),
            ));
        }
    }
    rows
}

fn verb(name: &str) -> String {
    match name {
        READ_FILE => "Read",
        LIST_DIRECTORY => "List",
        SEARCH_TEXT => "Search",
        "view_image" => "View",
        "skills_list" => "List skills",
        "skills_read" => "Read skill",
        "enable_skill" => "Enable skill",
        "disable_skill" => "Disable skill",
        "list_mcp_resources" => "List resources",
        "list_mcp_resource_templates" => "List resource templates",
        "read_mcp_resource" => "Read resource",
        "search_tools" | "tool_search" | "__hanafubuki_native_tool_search" => "Search tools",
        "list_tools" => "List tools",
        "web_search" => "Search",
        "advanced_search" => "Advanced search",
        "multi_search" => "Multi-engine search",
        "fetch_web_page" => "Fetch page",
        "platform_search" => "Search platform",
        "video_search" => "Search videos",
        "domain_search" => "Search domain",
        "weather" => "Check weather",
        "research" => "Research",
        "cache_search" => "Search cache",
        "free_search_test" => "Test search providers",
        "create_goal" => "Create goal",
        "get_goal" => "Read goal",
        "update_goal" => "Update goal",
        "request_user_input" | "request_user_input_async" => "Ask",
        "update_plan" => "Update plan",
        "write_stdin" => "Interact with",
        "resize_execution" => "Resize",
        "memories__list" => "List memories",
        "memories__search" => "Search memories",
        "memories__read" => "Read memory",
        "memories__add_ad_hoc_note" => "Queue memory note",
        "read_thread" => "Read conversation",
        "decompress" => "Restore context",
        "search_context" => "Search context",
        "new_context" => "Start new context",
        "acp_status" => "Read context status",
        "acp_cache" => "Manage context cache",
        "absorb" => "Absorb content",
        "acp_retrieve" => "Retrieve stored content",
        "acp_rule" => "Manage context rules",
        name => name,
    }
    .to_string()
}

/// How much a call found, or that it failed.
fn extent(call: &ToolCall) -> Option<Span<'static>> {
    let outcome = call.outcome.as_ref()?;
    if failed(call) {
        return Some(" (failed)".red());
    }
    let extent = match outcome.display.as_ref()? {
        AgentToolDisplay::Listing { entries, .. } => counted(entries.len(), "entry", "entries"),
        AgentToolDisplay::Search { matches, .. } if matches.is_empty() => "no matches".to_string(),
        AgentToolDisplay::Search { matches, .. } => counted(matches.len(), "match", "matches"),
        AgentToolDisplay::WebSearch { results, .. } if results.is_empty() => {
            "no results".to_string()
        }
        AgentToolDisplay::WebSearch { results, .. } => counted(results.len(), "result", "results"),
        _ => return None,
    };
    Some(format!(" ({extent})").dim())
}

/// The call's header, then its details under it.
fn expanded_call(call: &ToolCall, extent: Extent) -> Vec<Line<'static>> {
    let view = call.view(extent.nested());
    let mut lines = wrapped(Line::from(view.title), extent.columns, "  ");
    lines.extend(prefix_lines(view.details, "  ".into(), "  ".into()));
    lines
}

impl super::ToolCallCell {
    pub(super) fn group_members(
        &self,
        width: u16,
        expanded: &std::collections::HashSet<String>,
    ) -> Option<super::super::ToolGroupLines> {
        let group = self.group()?;
        if !self.compact && self.calls.len() == 1 {
            return None;
        }
        let calls: Vec<_> = self.calls.iter().map(|call| call.read()).collect();
        let mut lines = if self.compact {
            vec![super::super::turn_tools::disclosure_line(
                summary(group, &calls),
                width,
                true,
                4,
            )]
        } else {
            group_frame(group, &calls, Vec::new(), width)
        };
        let mut headers = Vec::new();
        let indent = 4.min(width.saturating_sub(1));
        let inner = width.saturating_sub(indent).max(1);
        let padding = " ".repeat(usize::from(indent));
        for call in &calls {
            let open = expanded.contains(&call.member_id);
            let mut view = call.view(Extent::new(inner, open));
            if open || view.hidden.is_some() || call.name == super::EXEC_COMMAND {
                headers.push((lines.len(), call.member_id.clone()));
                let arrow = if open { "▾ " } else { "▸ " };
                view.title.insert(0, arrow.dim());
            }
            let contents = if open { view.details } else { view.preview };
            let rows = frame(
                call.bullet(view.failed),
                view.title,
                call.clock(),
                contents,
                inner,
            );
            lines.extend(prefix_lines(
                rows,
                padding.clone().into(),
                padding.clone().into(),
            ));
        }
        Some(super::super::ToolGroupLines { lines, headers })
    }

    pub(super) fn lines(&self, width: u16, extent: Extent) -> Vec<Line<'static>> {
        if let Some(plan) = self.plan() {
            return if extent.raw {
                plan.raw_lines()
            } else if extent.expanded {
                plan.display_lines(width)
            } else {
                plan.compact_lines(width)
            };
        }
        let group = self.group();
        let calls: Vec<_> = self.calls.iter().map(|c| c.read()).collect();
        if self.compact && !extent.raw {
            if let Some(group) = group {
                let mut lines = vec![super::super::turn_tools::disclosure_line(
                    summary(group, &calls),
                    width,
                    extent.expanded,
                    4,
                )];
                if extent.expanded {
                    for call in &calls {
                        lines.extend(expanded_call(call, extent));
                    }
                }
                return lines;
            }
        }
        match &calls[..] {
            [call] if matches!(group, None | Some(ToolGroup::Exploration)) => {
                let view = call.view(extent);
                let body = if extent.expanded {
                    view.details
                } else {
                    view.preview
                };
                let bullet = call.bullet(view.failed);
                frame(bullet, view.title, call.clock(), body, width)
            }
            calls => lines(
                group.unwrap_or(ToolGroup::Exploration),
                calls,
                width,
                extent,
            ),
        }
    }
}

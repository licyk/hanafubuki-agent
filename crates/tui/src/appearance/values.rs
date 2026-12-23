// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! What the status line's items and the terminal's title show: the
//! session's values as text, read from its snapshot.

use std::time::Instant;

use super::items::{StatusLineItem, TerminalTitleItem};
use super::{display_directory, spinner_frame, SurfaceValues, APP_NAME};
use crate::agent_bridge::UsageSummary;
use crate::history_cell::{format_tokens_compact, permission_mode_name};
use hanafubuki_agent_foundation::agent_settings::AgentPermissionMode;

/// The longest goal objective the status line shows.
const GOAL_CHARS: usize = 40;

impl SurfaceValues {
    pub(crate) fn status_value(&self, item: StatusLineItem) -> Option<String> {
        let status = self.status.as_ref();
        let usage = status.and_then(|status| status.usage.as_ref());
        let effort = status.and_then(|status| status.reasoning_effort.clone());
        let model = status.map_or(&self.model, |status| &status.model);
        match item {
            StatusLineItem::Model => Some(model.clone()).filter(|model| !model.is_empty()),
            StatusLineItem::ModelWithReasoning => {
                let model = Some(model.clone()).filter(|model| !model.is_empty())?;
                Some(match effort {
                    Some(effort) => format!("{model} {effort}"),
                    None => model,
                })
            }
            StatusLineItem::Reasoning => effort,
            StatusLineItem::Terminals => count(
                status
                    .and_then(|status| status.tree_background.as_ref())
                    .map_or(0, |background| background.work.terminals),
                "terminal",
            ),
            StatusLineItem::Agents => count(
                status
                    .and_then(|status| status.tree_background.as_ref())
                    .map_or(0, |background| background.work.agents),
                "agent",
            ),
            StatusLineItem::Warnings => count(self.warnings, "warning"),
            StatusLineItem::CurrentDir => Some(display_directory(&self.directory)),
            StatusLineItem::GitBranch => status.and_then(|status| status.git_branch.clone()),
            StatusLineItem::ContextRemaining => {
                context_percent_used(usage).map(|used| format!("Context {}% left", 100 - used))
            }
            StatusLineItem::ContextUsed => {
                context_percent_used(usage).map(|used| format!("Context {used}% used"))
            }
            StatusLineItem::ContextWindow => usage
                .and_then(|usage| usage.context)
                .map(|(_, window)| format!("Context {}", format_tokens_compact(window))),
            StatusLineItem::ContextUsedTokens => usage
                .and_then(|usage| usage.context)
                .map(|(used, _)| format!("{} used", format_tokens_compact(used))),
            StatusLineItem::ContextLeftTokens => {
                usage.and_then(|usage| usage.context).map(|(used, window)| {
                    format!(
                        "{} left",
                        format_tokens_compact(window.saturating_sub(used))
                    )
                })
            }
            StatusLineItem::CacheHitRate => {
                let usage = usage.filter(|usage| usage.cache_reported)?;
                let total = usage.last_input_tokens.max(1);
                let rate = usage.cache_read_tokens.saturating_mul(100) / total;
                Some(format!("Cache {rate}% hit"))
            }
            StatusLineItem::CacheHitTokens => {
                let usage = usage.filter(|usage| usage.cache_reported)?;
                Some(format!(
                    "Cache {} read",
                    format_tokens_compact(usage.cache_read_tokens)
                ))
            }
            StatusLineItem::CacheMissTokens => {
                let usage = usage.filter(|usage| usage.cache_reported)?;
                // The prompt total is uncached input plus what the cache
                // read and wrote, so the rest is what it did not answer.
                let miss = usage
                    .last_input_tokens
                    .saturating_sub(usage.cache_read_tokens)
                    .saturating_sub(usage.cache_write_tokens);
                Some(format!("Cache {} uncached", format_tokens_compact(miss)))
            }
            StatusLineItem::UsedTokens => usage
                .map(|usage| usage.input_tokens + usage.output_tokens)
                .filter(|total| *total > 0)
                .map(|total| format!("{} used", format_tokens_compact(total))),
            StatusLineItem::TotalInputTokens => {
                usage.map(|usage| format!("{} in", format_tokens_compact(usage.input_tokens)))
            }
            StatusLineItem::TotalOutputTokens => {
                usage.map(|usage| format!("{} out", format_tokens_compact(usage.output_tokens)))
            }
            StatusLineItem::TokenSpeed => self.token_speed.map(|speed| format!("{speed:.1} tok/s")),
            StatusLineItem::SessionId => status.map(|status| status.session_id.to_string()),
            StatusLineItem::SessionTitle => self.session_title(),
            StatusLineItem::TaskProgress => self.task_progress(),
            StatusLineItem::PermissionMode => status
                .and_then(|status| status.permission_mode)
                .map(|mode: AgentPermissionMode| permission_mode_name(mode).to_string()),
            StatusLineItem::Plan => self.plan_mode.then(|| "plan".to_string()),
            StatusLineItem::Goal => status.and_then(|status| status.goal.as_ref()).map(|goal| {
                let objective: String = goal.objective.chars().take(GOAL_CHARS).collect();
                let ellipsis = if goal.objective.chars().count() > GOAL_CHARS {
                    "…"
                } else {
                    ""
                };
                let state = format!("{:?}", goal.status).to_lowercase();
                format!("Goal: {objective}{ellipsis} ({state})")
            }),
            StatusLineItem::Advisor => status
                .and_then(|s| s.advisor.as_ref())
                .filter(|a| a.active || a.consultations > 0)
                .map(|a| {
                    let budget = a.limit.map(|n| format!("/{n}")).unwrap_or_default();
                    format!(
                        "Advisor {}{budget}{}",
                        a.consultations,
                        if a.active { "" } else { " (off)" }
                    )
                }),
            StatusLineItem::Role => status
                .and_then(|status| status.role.clone())
                .map(|role| format!("Role: {role}")),
            StatusLineItem::Compression => {
                status
                    .and_then(|status| status.compression)
                    .map(|compression| {
                        let blocks = match compression.active_blocks {
                            1 => "1 block".to_string(),
                            count => format!("{count} blocks"),
                        };
                        format!(
                            "{blocks}, {} saved",
                            format_tokens_compact(compression.tokens_compressed)
                        )
                    })
            }
        }
    }

    pub(crate) fn title_value(&self, item: TerminalTitleItem, now: Instant) -> Option<String> {
        match item {
            TerminalTitleItem::AppName => Some(APP_NAME.to_string()),
            TerminalTitleItem::ProjectName => std::path::Path::new(&self.directory)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            TerminalTitleItem::CurrentDir => Some(display_directory(&self.directory)),
            TerminalTitleItem::Activity => {
                self.task_running.then(|| spinner_frame(now).to_string())
            }
            TerminalTitleItem::RunState => Some(
                if self.task_running {
                    "Working"
                } else {
                    "Ready"
                }
                .to_string(),
            ),
            TerminalTitleItem::SessionTitle => self.session_title(),
            TerminalTitleItem::Model => self.status_value(StatusLineItem::Model),
            TerminalTitleItem::TaskProgress => self.task_progress(),
        }
    }

    fn session_title(&self) -> Option<String> {
        self.status.as_ref()?.title.clone()
    }

    fn task_progress(&self) -> Option<String> {
        let (done, total) = self.status.as_ref()?.task_progress?;
        (total > 0).then(|| format!("Tasks {done}/{total}"))
    }
}

/// `n` and its noun, `1 agent` or `3 agents`; `None` while there is none.
fn count(n: usize, noun: &str) -> Option<String> {
    (n > 0).then(|| match n {
        1 => format!("1 {noun}"),
        n => format!("{n} {noun}s"),
    })
}

/// The share of the context window in use, when the window is known.
fn context_percent_used(usage: Option<&UsageSummary>) -> Option<u64> {
    let (consumed, window) = usage?.context.filter(|(_, window)| *window > 0)?;
    Some((consumed.saturating_mul(100) / window).min(100))
}

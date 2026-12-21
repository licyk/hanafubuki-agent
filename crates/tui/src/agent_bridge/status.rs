//! What the status line and the terminal title show of the session
//! ([`SessionStatus`]): read from its snapshot when something it shows
//! changes (a commit's usage, a new title or plan, a compaction, the end
//! of a turn, a model or role change, a change of its subagents, which also
//! changes what its background work holds open), with the configured
//! permission mode and the goal, which are read once when the session opens
//! and kept. The chat also reads there whether the session's model is known
//! not to read images, and whether it waits on its background work.

use hanafubuki_agent_client_types::AgentBackgroundStatus;
use hanafubuki_agent_foundation::agent_settings::AgentPermissionMode;
use hanafubuki_agent_session_types::{
    AgentCompressionSummary, AgentGoal, AgentSessionId, AgentTaskPlanStepStatus,
};

use super::{AgentBridge, AgentReply, TurnUpdate};
use hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SessionStatus {
    pub(crate) advisor: Option<hanafubuki_agent_client_types::AdvisorSessionStatus>,
    pub(crate) session_id: AgentSessionId,
    pub(crate) title: Option<String>,
    pub(crate) agent_label: String,
    pub(crate) model: String,
    pub(crate) reasoning_effort: Option<String>,
    pub(crate) usage: Option<UsageSummary>,
    /// The latest plan's completed steps and all its steps.
    pub(crate) task_progress: Option<(usize, usize)>,
    /// The session's own mode, else the configured one once it is read.
    pub(crate) permission_mode: Option<AgentPermissionMode>,
    pub(crate) goal: Option<AgentGoal>,
    /// The branch the workspace's first root has checked out.
    pub(crate) git_branch: Option<String>,
    /// What the hierarchical compression folded, when it ran.
    pub(crate) compression: Option<AgentCompressionSummary>,
    /// The session's role; none for `default`.
    pub(crate) role: Option<String>,
    /// Why the session sends its model no image (the kernel refuses a
    /// message with one); `None` when it sends them, or nothing says.
    pub(crate) images_refused: Option<String>,
    /// What its background work holds open, and whether it is woken for it.
    pub(crate) tree_background: Option<AgentBackgroundStatus>,
    pub(crate) background: Option<AgentBackgroundStatus>,
}

/// The session's tokens so far, and its context when the window is known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct UsageSummary {
    pub(crate) input_tokens: u64,
    pub(crate) output_tokens: u64,
    /// The output tokens of the last response alone, which the speed
    /// divides by its generation time.
    pub(crate) last_output_tokens: u64,
    /// The tokens in the context and the window's size.
    pub(crate) context: Option<(u64, u64)>,
    /// The last response's prompt total, and the part of it the Provider
    /// read from its cache and wrote to it. The rest is what the cache did
    /// not answer.
    pub(crate) last_input_tokens: u64,
    pub(crate) cache_read_tokens: u64,
    pub(crate) cache_write_tokens: u64,
    /// Whether any response reported a cache read or write: a Provider that
    /// reports none is not shown as never hitting.
    pub(crate) cache_reported: bool,
}

#[derive(Default)]
pub(super) struct StatusCache {
    open: Uuid,
    reading: bool,
    dirty: bool,
    latest: Option<Box<SessionStatus>>,
    pub(super) permission_mode: Option<AgentPermissionMode>,
    goal: Option<AgentGoal>,
    goal_changed: bool,
}

pub(crate) enum Read {
    View(Uuid, Option<Box<SessionStatus>>),
    Defaults(Uuid, Option<AgentPermissionMode>, Option<AgentGoal>),
}

impl SessionStatus {
    pub(super) fn initial(snapshot: &AgentSessionRuntimeSnapshot) -> Box<Self> {
        let session_id = snapshot.id;
        let selected = snapshot.selected_model();
        let task_progress = snapshot.task_plan.as_ref().map(|plan| {
            let done = plan
                .plan
                .iter()
                .filter(|step| step.status == AgentTaskPlanStepStatus::Completed)
                .count();
            (done, plan.plan.len())
        });
        Box::new(Self {
            advisor: None,
            session_id,
            agent_label: match snapshot.origin {
                Some(hanafubuki_agent_session_types::AgentSessionOrigin::Side) => {
                    "Side conversation".to_string()
                }
                _ if snapshot.parent_session_id.is_some() => format!(
                    "Agent {}",
                    snapshot
                        .title
                        .as_ref()
                        .map(|title| title.value.clone())
                        .unwrap_or_else(|| session_id.to_string())
                ),
                _ => "Main agent".to_string(),
            },
            title: snapshot.title.as_ref().map(|title| title.value.clone()),
            model: selected.model,
            reasoning_effort: selected
                .reasoning_effort
                .map(|effort| effort.as_str().to_string()),
            usage: snapshot.usage.as_ref().map(|usage| UsageSummary {
                input_tokens: usage.cumulative_input_tokens,
                output_tokens: usage.cumulative_output_tokens,
                last_output_tokens: usage.last_response_output_tokens,
                context: usage
                    .context_size_reported()
                    .zip(usage.context_window_tokens),
                last_input_tokens: usage.last_response_input_tokens,
                cache_read_tokens: usage.last_response_cache_read_tokens.unwrap_or(0),
                cache_write_tokens: usage.last_response_cache_write_tokens.unwrap_or(0),
                cache_reported: usage.cache_reporting_responses > 0,
            }),
            task_progress,
            permission_mode: None,
            goal: None,
            git_branch: None,
            compression: snapshot.compression,
            role: snapshot.role.clone(),
            images_refused: None,
            tree_background: None,
            background: None,
        })
    }
}

impl StatusCache {
    fn update(&mut self) -> Option<TurnUpdate> {
        let latest = self.latest.as_mut()?;
        latest.permission_mode = self.permission_mode;
        latest.goal.clone_from(&self.goal);
        Some(TurnUpdate::SessionStatus(latest.clone()))
    }

    fn begin(&mut self) -> Option<Uuid> {
        if self.reading {
            self.dirty = true;
            return None;
        }
        self.reading = true;
        Some(self.open)
    }

    fn accept(&mut self, read: Read) -> Option<TurnUpdate> {
        match read {
            Read::View(open, status) if self.open == open => {
                self.reading = false;
                if self.dirty {
                    return None;
                }
                self.latest = Some(status?);
            }
            Read::Defaults(open, mode, goal) if self.open == open => {
                self.permission_mode = self.permission_mode.or(mode);
                if !self.goal_changed {
                    self.goal = goal;
                }
            }
            _ => return None,
        }
        self.update()
    }
}

impl AgentBridge {
    /// Commits can arrive in bursts. While a read runs, coalesce them into
    /// one follow-up without painting the superseded response.
    pub(crate) fn send_session_status(&mut self) {
        let Some(session_id) = self.session_id else {
            return;
        };
        let Some(open) = self.status.begin() else {
            return;
        };
        let backend = self.backend.clone();
        self.spawn(async move {
            let status = backend
                .session_status_view(session_id)
                .await
                .ok()
                .map(|view| {
                    let mut status = SessionStatus::initial(&view.session);
                    status.advisor = view.advisor;
                    status.git_branch = view.git_branch;
                    status.images_refused = view.images_refused;
                    status.tree_background = view.tree_background;
                    status.background = view.background;
                    status
                });
            Ok(Some(AgentReply::Status(Read::View(open, status))))
        });
    }

    pub(super) fn load_session_status(&mut self, latest: Option<Box<SessionStatus>>) {
        let open = Uuid::new_v4();
        self.status = StatusCache {
            open,
            latest,
            ..StatusCache::default()
        };
        let Some(session_id) = self.session_id else {
            return;
        };
        self.send_session_status();
        let backend = self.backend.clone();
        self.spawn(async move {
            let (settings, goal) = tokio::join!(backend.settings_view(), backend.goal(session_id));
            Ok(Some(AgentReply::Status(Read::Defaults(
                open,
                settings.ok().map(|view| view.permission_mode),
                goal.ok().flatten(),
            ))))
        });
    }

    pub(super) fn status_loaded(&mut self, read: Read) -> Option<TurnUpdate> {
        let update = self.status.accept(read);
        if !self.status.reading && std::mem::take(&mut self.status.dirty) {
            self.send_session_status();
        }
        update
    }

    pub(super) fn goal_updated(&mut self, goal: Option<AgentGoal>) -> Option<TurnUpdate> {
        self.status.goal_changed = true;
        self.status.goal = goal;
        self.status.update()
    }
}

#[cfg(test)]
mod tests;

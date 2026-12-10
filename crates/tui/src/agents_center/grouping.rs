// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The headings the command center groups its sessions under (Codex's
//! `agents_overview_grouping.rs` and `AgentsOverviewProjectGroup`): the
//! project, the directory, the status or the model, cycled with `g` and
//! kept in `tui.agentsGrouping`.
//!
//! A project is the directory within the repository's main checkout, so a
//! session in one of the repository's worktrees (`/worktree`, `w`) falls
//! under the checkout it was made from; outside a repository it is the
//! directory. It is read from the `.git` file and the Git directory's
//! `commondir`, once for each directory: no process is started.

use super::status::{Group, Status};
pub(crate) use hanafubuki_agent_client_types::AgentProjectGroup as Place;
use hanafubuki_agent_session_types::AgentSessionSummary;
use hanafubuki_agent_settings_types::AgentAgentsGrouping;

/// What a heading is told apart by; its order is the headings' order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum HeadingKey {
    /// The pinned sessions, first whatever the grouping.
    Pinned,
    Status(Group),
    Path(Vec<u8>),
    Model(String),
    /// A session that recorded no directory, under last.
    NoDirectory,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Heading {
    pub(crate) key: HeadingKey,
    pub(crate) label: String,
}

impl Heading {
    pub(crate) fn pinned() -> Self {
        Self {
            key: HeadingKey::Pinned,
            label: "Pinned".to_string(),
        }
    }

    /// The heading `summary` (with `status`) falls under; `place` is its
    /// directory's.
    pub(crate) fn of(
        grouping: AgentAgentsGrouping,
        summary: &AgentSessionSummary,
        status: Status,
        place: Option<&Place>,
    ) -> Self {
        let path = |(key, label): &(Vec<u8>, String)| Self {
            key: HeadingKey::Path(key.clone()),
            label: label.clone(),
        };
        let no_directory = || Self {
            key: HeadingKey::NoDirectory,
            label: "No directory".to_string(),
        };
        match grouping {
            AgentAgentsGrouping::Status => Self {
                key: HeadingKey::Status(status.group),
                label: status.group.label().to_string(),
            },
            AgentAgentsGrouping::Model => {
                let model = Some(summary.model.as_str())
                    .filter(|model| !model.is_empty())
                    .unwrap_or("Unknown");
                Self {
                    key: HeadingKey::Model(model.to_string()),
                    label: model.to_string(),
                }
            }
            AgentAgentsGrouping::Project => {
                place.map_or_else(no_directory, |place| path(&place.project))
            }
            AgentAgentsGrouping::Directory => {
                place.map_or_else(no_directory, |place| path(&place.directory))
            }
        }
    }
}

/// The grouping `g` moves to.
pub(crate) fn next(grouping: AgentAgentsGrouping) -> AgentAgentsGrouping {
    match grouping {
        AgentAgentsGrouping::Project => AgentAgentsGrouping::Directory,
        AgentAgentsGrouping::Directory => AgentAgentsGrouping::Status,
        AgentAgentsGrouping::Status => AgentAgentsGrouping::Model,
        AgentAgentsGrouping::Model => AgentAgentsGrouping::Project,
    }
}

pub(crate) fn label(grouping: AgentAgentsGrouping) -> &'static str {
    match grouping {
        AgentAgentsGrouping::Project => "Project",
        AgentAgentsGrouping::Directory => "Directory",
        AgentAgentsGrouping::Status => "Status",
        AgentAgentsGrouping::Model => "Model",
    }
}

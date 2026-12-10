// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use std::time::{SystemTime, UNIX_EPOCH};

/// Where a warning comes from, as `/warnings` counts them.
#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
#[serde(rename_all = "camelCase")]
pub enum WarningSource {
    Configuration,
    Roles,
    Plugins,
    InstalledPlugins,
    Mcp,
    Hooks,
    Panics,
    Compaction,
    Interface,
}

impl WarningSource {
    pub fn name(self) -> &'static str {
        match self {
            Self::Configuration => "configuration",
            Self::Roles => "roles",
            Self::Plugins => "plugins",
            Self::InstalledPlugins => "installed plugins",
            Self::Mcp => "MCP",
            Self::Hooks => "hooks",
            Self::Panics => "panics",
            Self::Compaction => "compaction",
            Self::Interface => "interface",
        }
    }
}

/// One warning: where from, what it says, and when (the time it was
/// found, for a condition that holds now).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Warning {
    pub source: WarningSource,
    pub text: String,
    pub at_unix_ms: u64,
}

impl Warning {
    pub fn new(source: WarningSource, text: String) -> Self {
        Self {
            source,
            text,
            at_unix_ms: now_unix_ms(),
        }
    }

    /// What dismissing it is remembered by.
    pub fn key(&self) -> String {
        format!("{}\n{}", self.source.name(), self.text)
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

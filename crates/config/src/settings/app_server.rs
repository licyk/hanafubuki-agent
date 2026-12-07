//! `[appServer]`: what the app-server daemon does when nothing is asking it
//! anything.
//!
//! A daemon that outlives its clients is what lets a turn keep running while
//! the host that started it is gone, and it is also a process left on the
//! machine. These two settings are the trade: how long it waits, and whether
//! a connection alone keeps it up.

use hanafubuki_agent_foundation::settings::{SettingKind, SettingSpec};
use serde::{Deserialize, Serialize};

use crate::fields::FieldRead;
use crate::sections::{described, SettingsGroup, SettingsRead, SettingsSection};

const SECTION: &str = "appServer";
const IDLE_EXIT_MINUTES: &str = "idleExitMinutes";
const IDLE_EXIT_WHEN_NO_CONNECTIONS: &str = "idleExitWhenNoConnections";

/// `[appServer]`: when the daemon ends itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAppServerSettings {
    /// Minutes of idleness before the daemon exits; `0` never exits.
    pub idle_exit_minutes: u64,
    /// Whether a standing connection alone keeps it up: the daemon waits for
    /// both an empty machine and no connection when this is set.
    pub idle_exit_when_no_connections: bool,
}

impl Default for AgentAppServerSettings {
    fn default() -> Self {
        Self {
            idle_exit_minutes: 0,
            idle_exit_when_no_connections: true,
        }
    }
}

impl AgentAppServerSettings {
    /// How long an idle daemon waits before it ends itself.
    pub fn idle_exit(&self) -> Option<std::time::Duration> {
        (self.idle_exit_minutes > 0)
            .then(|| std::time::Duration::from_secs(self.idle_exit_minutes * 60))
    }
}

pub(crate) fn section() -> SettingsSection {
    SettingsSection::new(
        "app-server",
        "App server",
        SettingsGroup::General,
        22,
        vec![
            described(
                SettingSpec::new(
                    "appServer.idleExitMinutes",
                    "Idle exit (minutes)",
                    SettingKind::Integer {
                        minimum: Some(0),
                        maximum: None,
                    },
                ),
                "How long the daemon waits with nothing to do before it exits; `0` keeps it running",
            ),
            described(
                SettingSpec::new(
                    "appServer.idleExitWhenNoConnections",
                    "Idle exit needs no connections",
                    SettingKind::Boolean,
                ),
                "Whether a standing connection alone keeps the daemon up; a running turn always does",
            ),
        ],
    )
}

/// Reads `[appServer]`. A table that is not one, or a key it cannot use,
/// falls back to the default rather than failing the whole configuration.
pub(crate) fn decode(read: &mut SettingsRead<'_>) -> AgentAppServerSettings {
    let defaults = AgentAppServerSettings::default();
    let settings =
        crate::fields::read_object(read.fields(), SECTION, &defaults, |fields, value| {
            match fields.read_quiet::<u64>(IDLE_EXIT_MINUTES, Ok) {
                FieldRead::Valid(minutes) => value.idle_exit_minutes = minutes,
                FieldRead::Invalid => {
                    fields.invalid(IDLE_EXIT_MINUTES, Some("a whole number of minutes"));
                }
                FieldRead::Missing => {}
            }
            match fields.read_quiet::<bool>(IDLE_EXIT_WHEN_NO_CONNECTIONS, Ok) {
                FieldRead::Valid(setting) => value.idle_exit_when_no_connections = setting,
                FieldRead::Invalid => {
                    fields.invalid(IDLE_EXIT_WHEN_NO_CONNECTIONS, Some("true or false"));
                }
                FieldRead::Missing => {}
            }
        });
    // The keys are recorded only when the section is there at all, which is
    // what makes a layer that sets neither fall through to the one below.
    if read.fields().raw(SECTION).is_some() {
        read.mark("appServer.idleExitMinutes");
        read.mark("appServer.idleExitWhenNoConnections");
    }
    settings
}

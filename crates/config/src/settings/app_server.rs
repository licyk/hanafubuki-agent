//! `[appServer]`: what the app-server daemon does when nothing is asking it
//! anything, and the additional listeners it opens on other machines' behalf.
//!
//! A daemon that outlives its clients is what lets a turn keep running while
//! the host that started it is gone, and it is also a process left on the
//! machine. These two settings are the trade: how long it waits, and whether
//! a connection alone keeps it up. A daemon the terminal launched serves this
//! machine over its private socket; `remoteListen` names addresses it also
//! serves over WebSocket, for a peer on a Tailscale tailnet or any other
//! address the operator reaches it at.

use hanafubuki_agent_foundation::settings::{SettingKind, SettingSpec};
use serde::{Deserialize, Serialize};

use crate::fields::FieldRead;
use crate::sections::{described, SettingsGroup, SettingsRead, SettingsSection};

const SECTION: &str = "appServer";
const IDLE_EXIT_MINUTES: &str = "idleExitMinutes";
const IDLE_EXIT_WHEN_NO_CONNECTIONS: &str = "idleExitWhenNoConnections";
const REMOTE_LISTEN: &str = "remoteListen";
const REMOTE_TOKEN: &str = "remoteToken";

/// `[appServer]`: when the daemon ends itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAppServerSettings {
    /// Minutes of idleness before the daemon exits; `0` never exits.
    pub idle_exit_minutes: u64,
    /// Whether a standing connection alone keeps it up: the daemon waits for
    /// both an empty machine and no connection when this is set.
    pub idle_exit_when_no_connections: bool,
    /// The addresses the daemon also serves WebSocket on, beyond its private
    /// socket. Empty (the default) serves this machine only.
    pub remote_listen: Vec<String>,
    /// The bearer token a remote listener checks; unset generates one and
    /// keeps it beside the data directory.
    pub remote_token: Option<String>,
}

impl Default for AgentAppServerSettings {
    fn default() -> Self {
        Self {
            idle_exit_minutes: 0,
            idle_exit_when_no_connections: true,
            remote_listen: Vec::new(),
            remote_token: None,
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
            described(
                SettingSpec::new(
                    "appServer.remoteListen",
                    "Remote listen addresses",
                    SettingKind::TextList {
                        maximum_items: None,
                        maximum_item_chars: None,
                    },
                ),
                "Addresses this machine's daemon also serves over WebSocket (for example `100.64.0.7:8788`), for a peer on a tailnet; empty serves this machine only",
            ),
            described(
                SettingSpec::new(
                    "appServer.remoteToken",
                    "Remote token",
                    SettingKind::Text {
                        maximum_chars: None,
                        secret: true,
                        nullable: true,
                    },
                ),
                "The bearer token a remote listener checks; unset generates one and keeps it in the data directory",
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
            match fields.read_quiet::<Vec<String>>(REMOTE_LISTEN, Ok) {
                FieldRead::Valid(addresses) => value.remote_listen = addresses,
                FieldRead::Invalid => {
                    fields.invalid(REMOTE_LISTEN, Some("a list of `address:port` strings"));
                }
                FieldRead::Missing => {}
            }
            match fields.raw(REMOTE_TOKEN) {
                None => {}
                Some(serde_json::Value::Null) => value.remote_token = None,
                Some(serde_json::Value::String(token)) => {
                    value.remote_token = Some(token.clone());
                }
                Some(_) => fields.invalid(REMOTE_TOKEN, Some("a string or null")),
            }
        });
    // The keys are recorded only when the section is there at all, which is
    // what makes a layer that sets neither fall through to the one below.
    if read.fields().raw(SECTION).is_some() {
        read.mark("appServer.idleExitMinutes");
        read.mark("appServer.idleExitWhenNoConnections");
        read.mark("appServer.remoteListen");
        read.mark("appServer.remoteToken");
    }
    settings
}

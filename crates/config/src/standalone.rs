//! The settings only the standalone Agent reads from `config.toml`: what a
//! host supplies itself when it embeds the Agent (its proxy, its logger,
//! its interface). The settings API never writes them; `config set`
//! ([`crate::AgentConfig::set_user_value`]), the terminal interface
//! ([`crate::AgentConfig::write_tui_preferences`]) or a person does.

use hanafubuki_agent_foundation::settings::{
    SettingApply, SettingChoice, SettingKind, SettingSpec,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::sections::{
    described, no_rule, LayerRead, SettingsGroup, SettingsRead, SettingsSection,
};
use crate::tui::read_tui;
use crate::{AgentNetworkSettings, AgentTuiPreferences, ProxyMode};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStandaloneSettings {
    /// `[network]`.
    pub network: AgentNetworkSettings,
    /// The level of the standalone log file (`logLevel`).
    pub log_level: AgentLogLevel,
    /// `[tui]`.
    pub tui: AgentTuiPreferences,
    /// The instructions that replace the Agent's own (`instructions`), or
    /// the file they are read from (`instructionsFile`), which wins.
    pub instructions: Option<String>,
    pub instructions_file: Option<String>,
}

/// A change to the standalone settings from the configuration center: each
/// field present is replaced, and the write changes only those keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentStandaloneSettingsPatch {
    pub network: Option<AgentNetworkSettings>,
    pub log_level: Option<AgentLogLevel>,
}

impl AgentStandaloneSettingsPatch {
    pub(crate) fn into_write(self) -> crate::SettingsWrite {
        use crate::{SettingChange, SettingWriteOp};
        let mut changes = Vec::new();
        let mut set = |key: &str, value: Value| {
            changes.push(SettingChange {
                key: key.into(),
                op: SettingWriteOp::Set(value),
            })
        };
        if let Some(network) = self.network {
            set("network.proxyMode", serde_json::json!(network.proxy_mode));
            set("network.proxyUrl", serde_json::json!(network.proxy_url));
        }
        if let Some(level) = self.log_level {
            set("logLevel", Value::from(level.as_str()));
        }
        crate::SettingsWrite { changes }
    }
}

impl Default for AgentStandaloneSettings {
    fn default() -> Self {
        Self {
            network: AgentNetworkSettings::default(),
            log_level: AgentLogLevel::Info,
            tui: AgentTuiPreferences::default(),
            instructions: None,
            instructions_file: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentLogLevel {
    Off,
    Error,
    Warn,
    Info,
    Debug,
    /// The only level that records model and tool content.
    Trace,
}
impl AgentLogLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }
}

impl From<AgentLogLevel> for log::LevelFilter {
    fn from(level: AgentLogLevel) -> Self {
        match level {
            AgentLogLevel::Off => Self::Off,
            AgentLogLevel::Error => Self::Error,
            AgentLogLevel::Warn => Self::Warn,
            AgentLogLevel::Info => Self::Info,
            AgentLogLevel::Debug => Self::Debug,
            AgentLogLevel::Trace => Self::Trace,
        }
    }
}

/// The instructions a person writes in place of this build's own; they are not
/// network settings, so they have a section of their own.
pub(crate) fn instructions_section() -> SettingsSection {
    SettingsSection::new(
        "instructions",
        "Instructions",
        SettingsGroup::General,
        15,
        vec![
            SettingSpec {
                apply: SettingApply::NextLaunch,
                keywords: vec!["prompt".into(), "system".into()],
                ..described(
                    SettingSpec::new(
                        "instructionsFile",
                        "Instructions file",
                        SettingKind::Text {
                            maximum_chars: None,
                            secret: false,
                            nullable: true,
                        },
                    ),
                    "A file whose text replaces the Agent's own instructions; a relative path resolves \
                     against the workspace, and it wins over `instructions`",
                )
            },
            SettingSpec {
                apply: SettingApply::NextLaunch,
                keywords: vec!["prompt".into(), "system".into()],
                ..described(
                    SettingSpec::new(
                        "instructions",
                        "Instructions",
                        SettingKind::Text {
                            maximum_chars: None,
                            secret: false,
                            nullable: true,
                        },
                    ),
                    "Text that replaces the Agent's own instructions, used when `instructionsFile` is \
                     unset or unreadable",
                )
            },
        ],
    )
}

pub(crate) fn network_section() -> SettingsSection {
    SettingsSection::new(
        "network",
        "Network proxy",
        SettingsGroup::Network,
        10,
        vec![
            described(
                SettingSpec::new(
                    "network.proxyMode",
                    "Proxy mode",
                    SettingKind::Choice {
                        values: [
                            ("system", "Use system proxy"),
                            ("manual", "Manual proxy"),
                            ("disabled", "No proxy"),
                        ]
                        .into_iter()
                        .map(|(v, l)| SettingChoice::new(v, l))
                        .collect(),
                    },
                ),
                "How the Agent connects to the network",
            ),
            described(
                SettingSpec::new(
                    "network.proxyUrl",
                    "Manual proxy address",
                    SettingKind::Text {
                        maximum_chars: None,
                        secret: true,
                        nullable: true,
                    },
                ),
                "The proxy URL used in manual mode",
            ),
        ],
    )
}

pub(crate) fn logging_section() -> SettingsSection {
    SettingsSection::new(
        "logging",
        "Logging",
        SettingsGroup::General,
        25,
        vec![SettingSpec {
            apply: SettingApply::NextLaunch,
            keywords: vec!["log".into()],
            ..described(
                SettingSpec::new(
                    "logLevel",
                    "Log level",
                    SettingKind::Choice {
                        values: [
                            ("off", "Off"),
                            ("error", "Error"),
                            ("warn", "Warn"),
                            ("info", "Info"),
                            ("debug", "Debug"),
                            ("trace", "Trace"),
                        ]
                        .into_iter()
                        .map(|(value, label)| SettingChoice::new(value, label))
                        .collect(),
                    },
                ),
                "The log file's level; only trace records model and tool content",
            )
        }],
    )
}

/// The standalone settings `object` holds, each read by its spec, a missing
/// or invalid one taking its value in `defaults`.
pub(crate) fn decode_standalone(
    object: &Map<String, Value>,
    defaults: &AgentStandaloneSettings,
    report: &mut LayerRead,
) -> AgentStandaloneSettings {
    let mut normalized;
    let layer = if object
        .get("network")
        .is_some_and(|v| v.get("proxy").is_some())
    {
        normalized = object.clone();
        crate::network::normalize_layer(&mut normalized);
        &normalized
    } else {
        object
    };
    let mut read = SettingsRead::new(layer, report);
    let proxy_url = read.read("network.proxyUrl", &defaults.network.proxy_url, |value| {
        value
            .as_deref()
            .map(crate::network::validate_url)
            .transpose()
            .map(drop)
    });
    let mut proxy_mode = read.read("network.proxyMode", &defaults.network.proxy_mode, no_rule);
    if proxy_mode == ProxyMode::Manual && proxy_url.is_none() {
        read.fields().invalid(
            "network.proxyMode",
            Some("manual mode needs network.proxyUrl"),
        );
        read.unmark("network.proxyMode");
        proxy_mode = defaults.network.proxy_mode;
    }
    let network = AgentNetworkSettings {
        proxy_mode,
        proxy_url,
    };
    let log_level = read.read("logLevel", &defaults.log_level, no_rule);
    let tui = read_tui(&mut read, &defaults.tui);
    let instructions = read
        .read("instructions", &defaults.instructions, no_rule)
        .filter(|text| !text.trim().is_empty());
    let instructions_file = read
        .read("instructionsFile", &defaults.instructions_file, no_rule)
        .filter(|path| !path.trim().is_empty());
    AgentStandaloneSettings {
        network,
        log_level,
        tui,
        instructions,
        instructions_file,
    }
}

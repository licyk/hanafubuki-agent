//! What each plugin row is, for the people who manage it: a summary of what
//! it gives the model or the user, and the options it takes
//! (`[pluginOptions.<row>]`). Every row of the host has exactly one
//! descriptor, a host's own rows included (`AgentHostPorts::plugins`).

use std::collections::BTreeMap;

use hanafubuki_agent_config::{
    AgentSettings, PluginOptionSchema, PluginOptionsSettings, ResolvedPluginOptions, SettingKind,
    SettingPicker, SettingSpec, SettingValue,
};
use hanafubuki_agent_plugin_execution::{
    COMMAND_TIMEOUT_MINUTES_LIMITS, DEFAULT_COMMAND_TIMEOUT_MINUTES,
};
use serde::{Deserialize, Serialize};

use crate::plugins::subagents_option_schema;

/// One row's descriptor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPluginDescriptor {
    /// The row's plugin name, as its `PluginDef` names it.
    pub name: &'static str,
    /// What the plugin gives the model or the user, in one line.
    pub summary: &'static str,
    /// The options it takes, a section of the settings catalog that the
    /// settings center edits; `None` for a row without options.
    pub options: Option<PluginOptionSchema>,
}

impl AgentPluginDescriptor {
    /// A row without options.
    pub fn new(name: &'static str, summary: &'static str) -> Self {
        Self {
            name,
            summary,
            options: None,
        }
    }

    pub fn with_options(mut self, options: PluginOptionSchema) -> Self {
        self.options = Some(options);
        self
    }
}

/// The descriptors of the Agent's own rows, the core ones first, in mount
/// order: what `config get` and `config set` check a plugin option against.
pub fn agent_plugin_descriptors() -> Vec<AgentPluginDescriptor> {
    let row = AgentPluginDescriptor::new;
    vec![
        row(
            "agent-host-services",
            "The services the Agent's plugins share",
        ),
        row(
            "agent-kernel",
            "The kernel's registries every plugin contributes to",
        ),
        row(
            "agent-wake",
            "Resumes a conversation when its background work reports",
        ),
        row(
            "web",
            "Multi-engine search, research and page fetching for the model",
        )
        .with_options({
            PluginOptionSchema {
                options: hanafubuki_agent_plugin_web::web_option_schema(),
            }
        }),
        row(
            "workspace-fs",
            "Listing, searching, reading and editing the workspace's files",
        )
        .with_options(PluginOptionSchema {
            options: vec![SettingSpec {
                default: Some(SettingValue::Boolean(false)),
                ..SettingSpec::new(
                    "applyPatchStreamingEvents",
                    "Preview patches while the model writes them",
                    SettingKind::Boolean,
                )
            }],
        }),
        row(
            "view-image",
            "Showing the model an image from the workspace",
        ),
        row("execution", "Running commands in the sandbox").with_options(execution_option_schema()),
        row("mcp", "The tools and resources of the MCP servers"),
        row("memory", "What the Agent remembers across sessions"),
        row(
            "skills",
            "The Skills catalog and the tools that read Skills",
        ),
        row("titles", "Titles for sessions"),
        row(
            "threads",
            "Reading conversations referenced by task mentions",
        ),
        row(
            "advisor",
            "A second opinion from a model selected by the user",
        )
        .with_options(crate::plugins::advisor_schema()),
        row("recap", "Catch-ups on a session"),
        row(
            "goal",
            "A session's goal, which continues the turn until it is met",
        ),
        row(
            "subagents",
            "Sub-agents a conversation spawns and waits for",
        )
        .with_options(subagents_option_schema()),
        row("review", "Code reviews in a read-only session"),
        row("worktree", "Git worktrees under the data directory"),
        row(
            "remote",
            "Driving a deepseek-harness agent over WebSocket JSON-RPC",
        )
        .with_options(remote_option_schema()),
        row("hooks", "The user's and the plugins' hooks"),
        row("plugins", "The installed plugins and their code"),
        row(
            "workspace-context",
            "The workspace's instructions, roots and environment",
        ),
        row(
            "permission-mode",
            "The permission mode and the sandbox, as the model reads them",
        ),
    ]
}

/// The `execution` row's options. Built here, since the plugin's crate
/// may not depend on the one that defines the schema, from the bounds and
/// default the plugin decodes with.
fn execution_option_schema() -> PluginOptionSchema {
    let (minimum, maximum) = COMMAND_TIMEOUT_MINUTES_LIMITS;
    PluginOptionSchema {
        options: vec![SettingSpec {
            summary: "How long a command may run before it is stopped (minutes)".to_string(),
            default: Some(SettingValue::Integer(
                DEFAULT_COMMAND_TIMEOUT_MINUTES as i64,
            )),
            ..SettingSpec::new(
                "commandTimeoutMinutes",
                "Command timeout",
                SettingKind::Integer {
                    minimum: Some(minimum as i64),
                    maximum: Some(maximum as i64),
                },
            )
        }]
        .into_iter()
        .chain(execution_environment_options())
        .collect(),
    }
}

/// The `remote` row's options: where the peer is, who it serves, and what
/// this client lets it ask.
fn remote_option_schema() -> PluginOptionSchema {
    let mut options = vec![
        SettingSpec {
            summary: "The peer's WebSocket endpoint".to_string(),
            default: Some(SettingValue::Text(String::new())),
            ..SettingSpec::new(
                "url",
                "Endpoint",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: false,
                },
            )
        },
        SettingSpec {
            summary: format!(
                "The token the endpoint is opened with; unset reads {}",
                hanafubuki_agent_plugin_remote::TOKEN_ENVIRONMENT
            ),
            default: Some(SettingValue::Null),
            ..SettingSpec::new(
                "token",
                "Token",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: true,
                    nullable: true,
                },
            )
        },
        SettingSpec {
            summary: "The working directory the peer's runtime opens in".to_string(),
            default: Some(SettingValue::Text(String::new())),
            ..SettingSpec::new(
                "cwd",
                "Working directory",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: false,
                },
            )
        },
        SettingSpec {
            summary: "The provider the peer's runtime serves".to_string(),
            picker: Some(SettingPicker::Provider),
            default: Some(SettingValue::Text(String::new())),
            ..SettingSpec::new(
                "provider",
                "Provider",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: false,
                },
            )
        },
        SettingSpec {
            summary: "The model the peer's runtime serves".to_string(),
            picker: Some(SettingPicker::Model {
                provider_key: "provider".into(),
            }),
            default: Some(SettingValue::Text(String::new())),
            ..SettingSpec::new(
                "model",
                "Model",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: false,
                },
            )
        },
        SettingSpec {
            summary: "Whether the peer may ask this client to decide an approval".to_string(),
            default: Some(SettingValue::Boolean(true)),
            ..SettingSpec::new(
                "approvalRequests",
                "Approval requests",
                SettingKind::Boolean,
            )
        },
        SettingSpec {
            summary: "Whether the peer may put a question to a person".to_string(),
            default: Some(SettingValue::Boolean(false)),
            ..SettingSpec::new("userQuestions", "User questions", SettingKind::Boolean)
        },
        SettingSpec {
            summary: "Offer driving the peer to the model as a tool, instead of only to the \
                      host application"
                .to_string(),
            default: Some(SettingValue::Boolean(false)),
            ..SettingSpec::new("exposeAsTool", "Offer as a tool", SettingKind::Boolean)
        },
        SettingSpec {
            summary: "The reasoning effort the peer is asked to run with".to_string(),
            reasoning_effort: true,
            default: Some(SettingValue::Null),
            ..SettingSpec::new(
                "reasoningEffort",
                "Reasoning effort",
                SettingKind::Text {
                    maximum_chars: Some(64),
                    secret: false,
                    nullable: true,
                },
            )
        },
        SettingSpec {
            summary: "The largest output the peer is asked for; unset leaves it to the peer"
                .to_string(),
            default: Some(SettingValue::Null),
            ..SettingSpec::new(
                "maxTokens",
                "Maximum output",
                SettingKind::Integer {
                    minimum: Some(1),
                    maximum: None,
                },
            )
        },
        SettingSpec {
            summary: "How long a request waits for its answer (seconds)".to_string(),
            default: Some(SettingValue::Integer(60)),
            ..SettingSpec::new(
                "requestTimeoutSeconds",
                "Request timeout",
                SettingKind::Integer {
                    minimum: Some(1),
                    maximum: Some(86_400),
                },
            )
        },
        SettingSpec {
            summary: "How long to wait before reconnecting (seconds)".to_string(),
            default: Some(SettingValue::Integer(2)),
            ..SettingSpec::new(
                "reconnectDelaySeconds",
                "Reconnect delay",
                SettingKind::Integer {
                    minimum: Some(1),
                    maximum: Some(600),
                },
            )
        },
    ];
    options.extend(tunnel_options());
    PluginOptionSchema { options }
}

/// The `remote` row's `tunnel` mode options: the SSH forward it runs. Kept
/// apart from the rest of the row's, since only one mode has any of them.
fn tunnel_options() -> Vec<SettingSpec> {
    use hanafubuki_agent_foundation::settings::SettingChoice;
    vec![
        SettingSpec {
            summary: "How the peer is reached: `direct` connects to the endpoint, `tunnel` \
                      runs an SSH forward to it, `relay` connects to a frame relay there, \
                      `socket` opens this machine's control socket at the path `url` names"
                .to_string(),
            default: Some(SettingValue::Text("direct".to_string())),
            ..SettingSpec::new(
                "mode",
                "Access mode",
                SettingKind::Choice {
                    values: ["direct", "tunnel", "relay", "socket"]
                        .into_iter()
                        .map(|value| SettingChoice::new(value, value))
                        .collect(),
                },
            )
        },
        SettingSpec {
            summary: "The host the SSH forward reaches, as ssh names it".to_string(),
            default: Some(SettingValue::Text(String::new())),
            ..SettingSpec::new(
                "tunnelHost",
                "Tunnel host",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: false,
                },
            )
        },
        SettingSpec {
            summary: "Where the forward lands, as the ssh host reads it; its loopback when empty"
                .to_string(),
            default: Some(SettingValue::Text(String::new())),
            ..SettingSpec::new(
                "tunnelDestination",
                "Tunnel destination",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: false,
                },
            )
        },
        SettingSpec {
            summary: "The ssh program; the system's when empty".to_string(),
            default: Some(SettingValue::Text("ssh".to_string())),
            ..SettingSpec::new(
                "tunnelSsh",
                "ssh program",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: false,
                },
            )
        },
        SettingSpec {
            summary: "The login name; unset leaves it to ~/.ssh/config".to_string(),
            default: Some(SettingValue::Null),
            ..SettingSpec::new(
                "tunnelUser",
                "Tunnel user",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: true,
                },
            )
        },
        SettingSpec {
            summary: "The SSH port; unset leaves it to ssh".to_string(),
            default: Some(SettingValue::Null),
            ..SettingSpec::new(
                "tunnelPort",
                "Tunnel port",
                SettingKind::Integer {
                    minimum: Some(1),
                    maximum: Some(65_535),
                },
            )
        },
        SettingSpec {
            summary: "The key file; unset leaves it to ssh's configuration and agent, and no \
                      credential is written here"
                .to_string(),
            default: Some(SettingValue::Null),
            ..SettingSpec::new(
                "tunnelIdentityFile",
                "Tunnel identity file",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: true,
                },
            )
        },
        SettingSpec {
            summary: "The peer's port on the tunnel host".to_string(),
            default: Some(SettingValue::Integer(i64::from(
                hanafubuki_agent_plugin_remote::DEFAULT_TUNNEL_REMOTE_PORT,
            ))),
            ..SettingSpec::new(
                "tunnelRemotePort",
                "Tunnel remote port",
                SettingKind::Integer {
                    minimum: Some(1),
                    maximum: Some(65_535),
                },
            )
        },
        SettingSpec {
            summary: "The loopback port the forward listens on; 0 has one picked".to_string(),
            default: Some(SettingValue::Integer(0)),
            ..SettingSpec::new(
                "tunnelLocalPort",
                "Tunnel local port",
                SettingKind::Integer {
                    minimum: Some(0),
                    maximum: Some(65_535),
                },
            )
        },
        SettingSpec {
            summary: "Further ssh arguments".to_string(),
            default: Some(SettingValue::TextList(Vec::new())),
            ..SettingSpec::new(
                "tunnelOptions",
                "Tunnel ssh options",
                SettingKind::TextList {
                    maximum_items: None,
                    maximum_item_chars: None,
                },
            )
        },
        SettingSpec {
            summary: "How long the forward is given to accept a connection (seconds)".to_string(),
            default: Some(SettingValue::Integer(10)),
            ..SettingSpec::new(
                "tunnelProbeTimeoutSeconds",
                "Tunnel probe timeout",
                SettingKind::Integer {
                    minimum: Some(1),
                    maximum: Some(600),
                },
            )
        },
        SettingSpec {
            summary: "How long a tunnel no connection uses is kept (seconds); 0 keeps it"
                .to_string(),
            default: Some(SettingValue::Integer(300)),
            ..SettingSpec::new(
                "tunnelIdleStopSeconds",
                "Tunnel idle stop",
                SettingKind::Integer {
                    minimum: Some(0),
                    maximum: Some(86_400),
                },
            )
        },
    ]
}

fn execution_environment_options() -> Vec<SettingSpec> {
    use hanafubuki_agent_foundation::settings::SettingChoice;
    let mut options = vec![SettingSpec {
        summary: "unfiltered inherits every UTF-8 environment variable without filtering; explicit values and automatic additions still apply".into(),
        default: Some(SettingValue::Text("all".into())),
        ..SettingSpec::new(
            "environmentInherit",
            "Inherited environment",
            SettingKind::Choice {
                values: ["all", "core", "none", "unfiltered"]
                    .into_iter()
                    .map(|value| SettingChoice::new(value, value))
                    .collect(),
            },
        )
    }];
    for (key, label, default) in [
        (
            "environmentIgnoreDefaultExcludes",
            "Keep KEY, SECRET and TOKEN variables",
            true,
        ),
        ("shellUseProfile", "Load PowerShell profiles", false),
        ("shellSnapshot", "Reuse POSIX shell startup state", true),
    ] {
        options.push(SettingSpec {
            default: Some(SettingValue::Boolean(default)),
            ..SettingSpec::new(key, label, SettingKind::Boolean)
        });
    }
    for (key, label) in [
        ("environmentExclude", "Exclude environment patterns"),
        ("environmentIncludeOnly", "Keep only environment patterns"),
        ("environmentSet", "Environment overrides (NAME=VALUE)"),
    ] {
        options.push(SettingSpec {
            default: Some(SettingValue::TextList(Vec::new())),
            ..SettingSpec::new(
                key,
                label,
                SettingKind::TextList {
                    maximum_items: None,
                    maximum_item_chars: None,
                },
            )
        });
    }
    options
}

/// Every row's descriptor, by name.
pub(crate) struct AgentPluginDescriptors {
    by_name: BTreeMap<&'static str, AgentPluginDescriptor>,
}

/// The rows a host may mount in place of the Agent's own: the ones whose
/// behaviour a host legitimately supplies — the `remote` row, whose
/// approvals the Agent can only refuse, since answering them is the host's
/// job. Every other row is the Agent's, so a host row cannot widen what a
/// capability does by taking its name.
pub(crate) const REPLACEABLE_ROWS: &[&str] = &["remote"];

impl AgentPluginDescriptors {
    /// The Agent's descriptors and the host's.
    ///
    /// A host row may take a replaceable row's place ([`REPLACEABLE_ROWS`]):
    /// its descriptor is the one kept, so the row it replaces is described by
    /// the host's. Any other name described twice is refused, since two
    /// descriptors for one row would leave which schema the settings are
    /// checked against to chance.
    pub(crate) fn new(host: Vec<AgentPluginDescriptor>) -> Result<Self, String> {
        let mut by_name = BTreeMap::new();
        for descriptor in agent_plugin_descriptors() {
            by_name.insert(descriptor.name, descriptor);
        }
        let mut replaced = Vec::new();
        for descriptor in host {
            let name = descriptor.name;
            if by_name.contains_key(name) {
                if !REPLACEABLE_ROWS.contains(&name) {
                    return Err(format!("the Agent plugin `{name}` has two descriptors"));
                }
                if replaced.contains(&name) {
                    return Err(format!(
                        "the host describes the Agent plugin `{name}` twice"
                    ));
                }
                replaced.push(name);
            }
            by_name.insert(name, descriptor);
        }
        Ok(Self { by_name })
    }

    pub(crate) fn get(&self, name: &str) -> Option<&AgentPluginDescriptor> {
        self.by_name.get(name)
    }

    /// Checks that each of the rows named `names` has a descriptor. Each
    /// name has one at most, and the host refuses a name twice.
    pub(crate) fn check_rows<'a>(
        &self,
        mut names: impl Iterator<Item = &'a str>,
    ) -> Result<(), String> {
        match names.find(|name| !self.by_name.contains_key(name)) {
            Some(name) => Err(format!(
                "the Agent plugin `{name}` has no descriptor (a host's row has its own in \
                 AgentHostPorts::plugins)"
            )),
            None => Ok(()),
        }
    }

    /// The options of every row that has some, as `settings` set them.
    pub(crate) fn resolve(
        &self,
        settings: &AgentSettings,
    ) -> BTreeMap<String, ResolvedPluginOptions> {
        self.with_options()
            .map(|(name, schema)| {
                (
                    name.to_string(),
                    settings.plugin_options.resolve(name, schema),
                )
            })
            .collect()
    }

    /// The schema of the row `name`, when it has options.
    pub(crate) fn options(&self, name: &str) -> Option<&PluginOptionSchema> {
        self.get(name)?.options.as_ref()
    }

    /// The schema of every row that has options, by its name.
    pub(crate) fn schemas(&self) -> BTreeMap<String, PluginOptionSchema> {
        self.with_options()
            .map(|(name, schema)| (name.to_string(), schema.clone()))
            .collect()
    }

    /// What the rows' tables set that cannot be used, as configuration
    /// warnings.
    pub(crate) fn issues(&self, options: &PluginOptionsSettings) -> Vec<String> {
        self.with_options()
            .flat_map(|(name, schema)| options.resolve(name, schema).issues)
            .collect()
    }

    fn with_options(&self) -> impl Iterator<Item = (&'static str, &PluginOptionSchema)> {
        self.by_name
            .iter()
            .filter_map(|(name, descriptor)| Some((*name, descriptor.options.as_ref()?)))
    }
}

#[cfg(test)]
mod tests;

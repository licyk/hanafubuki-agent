//! `providers list|add|remove|default|forget`. The list reads
//! `providers.toml`; the changes go through the running Agent's Provider
//! API, which keeps the default Provider usable and allocates the ids, and
//! `forget` through its model metadata.

use hanafubuki_agent::{
    AgentModelPolicyWriteRequest, AgentModelProtocol, AgentProviderDeleteRequest,
    AgentProviderDraft, AgentProviderHeaderSettings, AgentProviderWriteRequest, AgentRuntimeHost,
};

use crate::admin::{block_on, with_admin, Admin};
use crate::agent::Standalone;
use crate::cli::{GlobalArgs, Protocol, ProvidersCommand};
use crate::exit::Failure;
use hanafubuki_agent_app_server::{provider_registry_view, ManagementAction, ProviderRegistry};

pub(crate) fn run(global: &GlobalArgs, command: ProvidersCommand) -> Result<(), Failure> {
    match command {
        ProvidersCommand::List => {
            if let Some(admin) = crate::admin::running(global)? {
                let view = block_on(&admin, |a| async move { a.providers().await })?;
                print(&view);
                return Ok(());
            }
            let standalone = Standalone::open(global, AgentRuntimeHost::default())?;
            let registry = standalone.runtime.config().providers();
            standalone.shutdown();
            print(&provider_registry_view(registry.map_err(Failure::new)?));
            Ok(())
        }
        ProvidersCommand::Add {
            name,
            base_url,
            protocol,
            api_key_env,
            headers,
            disabled,
        } => {
            let api_token = match api_key_env {
                Some(variable) => Some(std::env::var(&variable).map_err(|_| {
                    Failure::usage(format!("the environment variable {variable} is not set"))
                })?),
                None => None,
            };
            let draft = AgentProviderDraft {
                display_name: name,
                enabled: !disabled,
                protocol: match protocol {
                    Protocol::Responses => AgentModelProtocol::Responses,
                    Protocol::ChatCompletions => AgentModelProtocol::ChatCompletions,
                    Protocol::AnthropicMessages => AgentModelProtocol::AnthropicMessages,
                    Protocol::GeminiGenerateContent => AgentModelProtocol::GeminiGenerateContent,
                    Protocol::GeminiInteractions => AgentModelProtocol::GeminiInteractions,
                },
                base_url,
                api_token,
                request_headers: headers
                    .iter()
                    .map(|header| {
                        header
                            .split_once('=')
                            .map(|(name, value)| AgentProviderHeaderSettings {
                                name: name.to_string(),
                                value: value.to_string(),
                            })
                            .ok_or_else(|| {
                                Failure::usage(format!("--header {header} is not NAME=VALUE"))
                            })
                    })
                    .collect::<Result<_, _>>()?,
            };
            with_admin(global, |agent| {
                block_on(agent, |agent| async move {
                    let before = agent.providers().await?;
                    agent
                        .apply::<()>(ManagementAction::WriteProvider {
                            request: AgentProviderWriteRequest {
                                expected_revision: before.revision,
                                provider_id: None,
                                provider: draft,
                            },
                        })
                        .await?;
                    let after = agent.providers().await?;
                    let added = after
                        .providers
                        .iter()
                        .find(|provider| !before.providers.iter().any(|old| old.id == provider.id));
                    if let Some(added) = added {
                        println!("added {}", added.id);
                    }
                    Ok::<_, String>(())
                })
            })
        }
        ProvidersCommand::Remove { id } => with_admin(global, |agent| {
            block_on(agent, |agent| async move {
                let registry = agent.providers().await?;
                agent
                    .apply::<()>(ManagementAction::DeleteProvider {
                        request: AgentProviderDeleteRequest {
                            expected_revision: registry.revision,
                            provider_id: id,
                        },
                    })
                    .await
                    .map(|_| ())
            })
        }),
        ProvidersCommand::Default { id, model } => with_admin(global, |agent| {
            block_on(agent, |agent| async move {
                let registry = agent.providers().await?;
                let mut policy = registry.model_policy;
                if let Some(model) = model {
                    policy.model = model;
                }
                agent
                    .apply::<()>(ManagementAction::SetModelPolicy {
                        request: AgentModelPolicyWriteRequest {
                            expected_revision: registry.revision,
                            default_provider_id: Some(id),
                            policy,
                        },
                    })
                    .await
                    .map(|_| ())
            })
        }),
        ProvidersCommand::Forget { id, model } => with_admin(global, |agent| {
            block_on(agent, |agent| async move {
                let forgotten = agent
                    .forget_learned_model_facts(&id, model.as_deref())
                    .await?;
                println!("forgot what was learned of {forgotten} model(s)");
                Ok::<_, String>(())
            })
        }),
    }
}

/// The Providers without their credentials: a token or a header value is
/// only said to be there.
fn print(registry: &ProviderRegistry) {
    let model = &registry.model_policy.model;
    println!("model: {}", if model.is_empty() { "(none)" } else { model });
    for provider in &registry.providers {
        let default = registry.default_provider_id.as_deref() == Some(provider.id.as_str());
        let headers = &provider.request_header_names;
        println!(
            "{} {}{}{}  {:?}  {}  token: {}{}",
            provider.id,
            provider.display_name,
            if default { " (default)" } else { "" },
            if provider.enabled { "" } else { " (disabled)" },
            provider.protocol,
            provider.base_url,
            if provider.token_configured {
                "set"
            } else {
                "none"
            },
            if headers.is_empty() {
                String::new()
            } else {
                format!("  headers: {}", headers.join(", "))
            },
        );
    }
}

impl Admin {
    async fn providers(&self) -> Result<ProviderRegistry, String> {
        match self {
            Self::Embedded(h) => h
                .provider_registry_snapshot()
                .await
                .map(provider_registry_view),
            Self::Daemon { service, .. } => {
                service
                    .request(
                        hanafubuki_agent_app_server_protocol::method::METHOD_PROVIDERS_REGISTRY,
                        &(),
                    )
                    .await
            }
        }
    }
    async fn forget_learned_model_facts(
        &self,
        id: &str,
        model: Option<&str>,
    ) -> Result<usize, String> {
        match self {
            Self::Embedded(h) => h.forget_learned_model_facts(id, model).await,
            Self::Daemon { service, .. } => {
                service
                    .request(
                        hanafubuki_agent_app_server_protocol::method::METHOD_MODEL_FORGET,
                        &hanafubuki_agent_app_server_protocol::payload::ModelForgetParams {
                            provider_id: id.into(),
                            model: model.map(str::to_owned),
                        },
                    )
                    .await
            }
        }
    }
}

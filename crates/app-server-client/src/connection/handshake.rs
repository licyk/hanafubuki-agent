use super::{
    protocol, request, request_frame, ApprovalDecider, QuestionAnswerer, RemoteConfig, ServerInfo,
    Shared, Writer,
};
use hanafubuki_agent_app_server_protocol::error::PROTOCOL_VERSION;
use hanafubuki_agent_app_server_protocol::payload::{
    ClientCapabilities, ClientInfo, InitializeParams, InitializeResult,
};
use std::sync::Arc;

/// What this client promises to answer, from the two things that answer it.
///
/// `approvalRequests` is not a setting and cannot disagree with reality: it
/// is whether a decider with a person behind it was composed. A client whose
/// decider is [`crate::RejectAll`] says it does not answer, and the peer refuses
/// locally — one round trip fewer, and a true statement instead of a false
/// one.
pub(super) fn capabilities(
    decider: &Arc<dyn ApprovalDecider>,
    answerer: &Arc<dyn QuestionAnswerer>,
) -> ClientCapabilities {
    ClientCapabilities {
        trajectory: true,
        rich_history: true,
        extensions: true,
        approval_requests: decider.answers(),
        user_questions: answerer.answers(),
    }
}

/// `initialize`, which every connection opens with: what this client
/// promises to answer, and what the server says it is.
pub(super) async fn initialize(
    shared: &Arc<Shared>,
    writer: &Writer,
    config: &RemoteConfig,
    capabilities: ClientCapabilities,
) -> Result<ServerInfo, String> {
    let params = serde_json::to_value(InitializeParams {
        protocol_version: PROTOCOL_VERSION,
        capabilities,
        client_info: Some(ClientInfo {
            name: "hanafubuki-agent".to_string(),
            version: Some(env!("CARGO_PKG_VERSION").to_string()),
        }),
    })
    .map_err(|error| format!("the initialize parameters could not be encoded: {error}"))?;
    let reply = request_frame(
        shared,
        writer,
        protocol::method::METHOD_INITIALIZE,
        params,
        config,
    )
    .await?;
    let result = match reply {
        Ok(value) => value,
        Err(error) => {
            let Some(protocol) = hanafubuki_agent_app_server_protocol::error::advertised_protocol(
                error.code,
                error.data.as_ref(),
            ) else {
                return Err(error.to_string());
            };
            // Read only the version, then close the incompatible connection.
            let info = request(
                shared,
                writer,
                protocol::method::METHOD_INITIALIZE,
                serde_json::json!({"protocolVersion":protocol}),
                config,
            )
            .await
            .ok();
            let version = info
                .as_ref()
                .and_then(|reply| reply.get("serverInfo")?.get("version")?.as_str())
                .unwrap_or("unknown");
            return Err(format!(
                "Remote server {version} · client {}: {error}. Manage updates on the server host.",
                env!("CARGO_PKG_VERSION")
            ));
        }
    };
    let initialized: InitializeResult = serde_json::from_value(result)
        .map_err(|error| format!("the peer's initialize result was not understood: {error}"))?;
    if initialized.protocol_version != PROTOCOL_VERSION {
        return Err(format!(
            "unsupported server protocol {}, expected {PROTOCOL_VERSION}",
            initialized.protocol_version
        ));
    }
    Ok(ServerInfo {
        trajectory: initialized.trajectory,
        trajectory_enabled: initialized.trajectory_enabled,
        rich_history: initialized.rich_history,
        extensions: initialized.extensions,
        instance: initialized.instance,
        platform: initialized.platform,
        name: initialized.server_info.name,
        version: initialized.server_info.version,
    })
}

pub(super) async fn initialize_threads(
    shared: &Arc<Shared>,
    writer: &Writer,
    config: &RemoteConfig,
) -> Result<hanafubuki_agent_app_server_protocol::threads::ThreadInitialized, String> {
    use hanafubuki_agent_app_server_protocol::{
        payload::ThreadInitialize,
        threads::{ThreadInitialized, THREAD_PROTOCOL_VERSION},
    };
    let params = ThreadInitialize {
        protocol_version: PROTOCOL_VERSION,
        threads: THREAD_PROTOCOL_VERSION,
        token: if config.mode == crate::RemoteMode::Socket {
            config.token.clone()
        } else {
            None
        },
    };
    let response = request_frame(
        shared,
        writer,
        protocol::method::METHOD_INITIALIZE,
        serde_json::to_value(params).map_err(|_| "Invalid thread initialization")?,
        config,
    )
    .await?
    .map_err(|_| "Thread authentication failed or the endpoint does not support collaboration")?;
    let initialized: ThreadInitialized = serde_json::from_value(response)
        .map_err(|_| "The endpoint does not support thread collaboration")?;
    if initialized.protocol_version != PROTOCOL_VERSION
        || initialized.threads.version != THREAD_PROTOCOL_VERSION
    {
        return Err("Incompatible thread collaboration version".into());
    }
    Ok(initialized)
}

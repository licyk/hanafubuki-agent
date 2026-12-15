use std::time::Duration;

use crate::transport::{websocket, Carrier};
use hanafubuki_agent::{
    AgentApplicationService, AgentCancellationToken, ThreadGrant, ThreadTransport,
};
use hanafubuki_agent_app_server_protocol::{
    error::{METHOD_NOT_FOUND, NOT_AUTHORIZED, PROTOCOL_VERSION},
    method::METHOD_INITIALIZE,
    payload::{ServerInfo, ThreadInitialize},
    threads::{ThreadCall, ThreadInitialized, THREAD_PROTOCOL_VERSION},
    Frame, RpcError,
};
use hanafubuki_agent_websocket_auth::{identify_capability, identify_upgrade, parse_token_sha256};
use serde_json::Value;
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

fn candidates(grants: Vec<ThreadGrant>) -> impl Iterator<Item = (ThreadGrant, [u8; 32])> {
    grants.into_iter().filter_map(|grant| {
        let digest = parse_token_sha256(grant.token_digest()).ok()?;
        Some((grant, digest))
    })
}

pub(super) async fn websocket(
    agent: AgentApplicationService,
    stream: tokio::net::TcpStream,
    mut stop: watch::Receiver<()>,
) -> Result<(), String> {
    let grants = agent.thread_grants(ThreadTransport::WebSocket).await?;
    let mut matched = None;
    #[allow(
        clippy::result_large_err,
        reason = "tungstenite specifies the handshake error response"
    )]
    let check = |request: &Request, response: Response| {
        matched = Some(
            identify_upgrade(request.headers(), candidates(grants)).map_err(websocket::refusal)?,
        );
        Ok(response)
    };
    let carrier = tokio::select! {
        result=websocket::upgrade(stream,check,false)=>result?,
        _=stop.changed()=>return Ok(()),
    };
    let grant = matched.ok_or("Thread authentication failed")?;
    serve(agent, carrier, Some(grant), stop).await
}

pub(super) async fn serve(
    agent: AgentApplicationService,
    carrier: Carrier,
    bearer: Option<ThreadGrant>,
    mut stop: watch::Receiver<()>,
) -> Result<(), String> {
    let Carrier {
        mut inbound,
        outbound,
        mut running,
        ..
    } = carrier;
    let first = tokio::select! {
        _=stop.changed()=>return Ok(()),
        end=&mut running=>return end,
        frame=inbound.recv()=>frame,
    };
    let Some(Frame::Request {
        id, method, params, ..
    }) = first
    else {
        return Ok(());
    };
    if method != METHOD_INITIALIZE {
        return Ok(());
    }
    let (grant, initialized) = initialize(&agent, bearer, params).await?;
    let reply =
        serde_json::to_value(initialized).map_err(|_| "Could not encode thread capabilities")?;
    if outbound.send(Frame::response(id, reply)).is_err() {
        return Ok(());
    }
    let invalidated = until_revoked(&agent, &grant);
    tokio::pin!(invalidated);
    loop {
        let frame = tokio::select! {
            _=stop.changed()=>return Ok(()),
            _=&mut invalidated=>return Ok(()),
            end=&mut running=>return end,
            frame=inbound.recv()=>frame,
        };
        let Some(Frame::Request {
            id, method, params, ..
        }) = frame
        else {
            return Ok(());
        };
        let cancel = AgentCancellationToken::default();
        let call = dispatch(&agent, &grant, &method, params, cancel.clone());
        tokio::pin!(call);
        let answer = tokio::select! {
            result=&mut call=>Some(result),
            _=stop.changed()=>None,
            _=&mut invalidated=>None,
            _=&mut running=>None,
        };
        let Some(result) = answer else {
            cancel.cancel();
            let _ = call.await;
            return Ok(());
        };
        let frame = match result {
            Ok(answer) => Frame::response(id, answer),
            Err(error) => Frame::error(id, error),
        };
        if outbound.send(frame).is_err() {
            return Ok(());
        }
    }
}

async fn initialize(
    agent: &AgentApplicationService,
    bearer: Option<ThreadGrant>,
    params: Option<Value>,
) -> Result<(ThreadGrant, ThreadInitialized), String> {
    let params: ThreadInitialize = serde_json::from_value(params.unwrap_or_default())
        .map_err(|_| "Invalid thread handshake")?;
    if params.protocol_version != PROTOCOL_VERSION || params.threads != THREAD_PROTOCOL_VERSION {
        return Err("Incompatible thread protocol".into());
    }
    let grant = match (bearer, params.token) {
        (Some(grant), None) => grant,
        (None, Some(token)) => {
            let grants = agent.thread_grants(ThreadTransport::Socket).await?;
            identify_capability(&token, candidates(grants))
                .map_err(|_| "Thread authentication failed")?
        }
        _ => return Err("Invalid thread authentication".into()),
    };
    let threads = agent.thread_handshake(&grant).await?;
    Ok((
        grant,
        ThreadInitialized {
            protocol_version: PROTOCOL_VERSION,
            server_info: ServerInfo {
                name: "hanafubuki-agent".into(),
                version: env!("CARGO_PKG_VERSION").into(),
            },
            threads,
        },
    ))
}

async fn until_revoked(agent: &AgentApplicationService, grant: &ThreadGrant) {
    let mut settings = agent.subscribe_thread_settings();
    let mut plugins = agent.subscribe_plugins();
    loop {
        // Only check the private grants file while a carrier is live. Its
        // writer may be another process. Session changes use subscriptions.
        tokio::select! {
            _=settings.changed()=>{},
            _=plugins.changed()=>{},
            _=tokio::time::sleep(Duration::from_secs(1))=>{},
        }
        if agent.thread_handshake(grant).await.is_err() {
            return;
        }
    }
}

async fn dispatch(
    service: &AgentApplicationService,
    grant: &ThreadGrant,
    method: &str,
    params: Option<Value>,
    cancel: AgentCancellationToken,
) -> Result<Value, RpcError> {
    if !method.starts_with("thread/") {
        return Err(RpcError::new(
            METHOD_NOT_FOUND,
            "Unavailable on a thread connection",
        ));
    }
    let call: ThreadCall = serde_json::from_value(params.unwrap_or_default())
        .map_err(|_| RpcError::invalid_params("params", "Invalid thread request"))?;
    if method != call.request.method() {
        return Err(RpcError::new(
            NOT_AUTHORIZED,
            "Thread operation not permitted",
        ));
    }
    let answer = service
        .handle_thread_call(grant, method, call, cancel)
        .await
        .map_err(|error| RpcError::new(NOT_AUTHORIZED, error))?;
    serde_json::to_value(answer).map_err(|_| RpcError::internal("Could not encode thread reply"))
}

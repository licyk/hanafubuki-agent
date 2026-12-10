//! One WebSocket connection to the peer: the write half, the requests
//! awaiting answers, and the read loop that routes frames to them, to the
//! approval decider, and to subscribers.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::{broadcast, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::config::RemoteConfig;
use crate::event::{ApprovalDecider, RemoteEvent, ServerInfo};
use crate::frames::FrameSink;
use crate::framing::{frame_text, FrameDecoder};
use crate::protocol;
use crate::question::{PendingQuestions, QuestionAnswerer, QuestionOutcome};
use hanafubuki_agent_app_server_protocol::error::PROTOCOL_VERSION;
use hanafubuki_agent_app_server_protocol::payload::{
    ClientCapabilities, ClientInfo, InitializeParams, InitializeResult,
};

/// What the read loop shares with the request side.
pub(crate) struct Shared {
    requests: Mutex<BTreeMap<u64, oneshot::Sender<Result<Value, String>>>>,
    events: broadcast::Sender<RemoteEvent>,
    questions: PendingQuestions,
    next_id: AtomicU64,
    closed: Mutex<Option<String>>,
    /// Where each driven session has been followed to: a reconnect resumes
    /// from here, so the events a subscriber already saw are not handed on
    /// again.
    driven: crate::driven::SharedDriven,
}

impl Shared {
    /// `events` is the service's own channel, not this connection's: a
    /// subscriber keeps listening across a reconnect, which is what lets a
    /// turn that kept running on the peer be followed by the interface that
    /// was showing it before the drop.
    pub(crate) fn new(channels: crate::channel::Channels) -> Self {
        Self {
            requests: Mutex::new(BTreeMap::new()),
            events: channels.events,
            questions: PendingQuestions::default(),
            next_id: AtomicU64::new(1),
            closed: Mutex::new(None),
            driven: channels.driven,
        }
    }

    fn next_request_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn fail_all(&self, reason: &str) {
        let mut requests = self.requests.lock();
        for (_, waiter) in std::mem::take(&mut *requests) {
            let _ = waiter.send(Err(reason.to_string()));
        }
        *self.closed.lock() = Some(reason.to_string());
        // The read loop is the only thing that knows the connection ended.
        // Without this, a caller waiting on a turn waits for its request to
        // time out and never learns why — while the turn itself is still
        // running on the peer.
        let _ = self.events.send(RemoteEvent::ConnectionLost {
            reason: reason.to_string(),
        });
    }

    /// Stops waiting for every question: a connection dropped or stopped
    /// withdraws the questions it was carrying, so a late answer is dropped.
    fn dismiss_questions(&self) {
        self.questions.clear();
    }

    pub(crate) fn closed_reason(&self) -> Option<String> {
        self.closed.lock().clone()
    }
}

/// The handle requests are written through: one writer task owns the sink so
/// a request and a notification cannot interleave inside a frame.
#[derive(Clone)]
pub(crate) struct Writer {
    outbound: tokio::sync::mpsc::UnboundedSender<Message>,
}

impl Writer {
    pub(crate) fn send(&self, value: Value) -> Result<(), String> {
        let mut line = serde_json::to_string(&value)
            .map_err(|error| format!("a frame could not be encoded: {error}"))?;
        line.push('\n');
        self.outbound
            .send(Message::Text(line.into()))
            .map_err(|_| "the connection is closed".to_string())
    }
}

/// A connection whose read loop has been started.
pub(crate) struct Live {
    _reader: ReaderTask,
    pub(crate) shared: Arc<Shared>,
    pub(crate) writer: Writer,
    pub(crate) server: ServerInfo,
    /// The tunnel this connection runs through, whose lease is held for as
    /// long as the connection is: dropping the connection stops the ssh
    /// child once nothing else uses it.
    pub(crate) _tunnel: Option<crate::tunnel::TunnelLease>,
}

struct ReaderTask(tokio::task::JoinHandle<()>);

impl Drop for ReaderTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) struct ClientHandlers {
    pub(crate) decider: Arc<dyn ApprovalDecider>,
    pub(crate) answerer: Arc<dyn QuestionAnswerer>,
    pub(crate) cancellation: hanafubuki_agent_foundation::cancellation::CancellationToken,
}

pub(crate) async fn connect(
    url: &str,
    config: &RemoteConfig,
    handlers: ClientHandlers,
    tunnel: Option<crate::tunnel::TunnelLease>,
    channels: crate::channel::Channels,
) -> Result<Live, String> {
    use crate::frames::{SocketSink, SocketSource, StreamSink, StreamSource};
    if config.mode == crate::config::RemoteMode::Socket {
        let stream = if config.expected_instance.is_some() {
            hanafubuki_agent_local_socket::UnixStream::connect_private(std::path::Path::new(url))
                .await
        } else {
            hanafubuki_agent_local_socket::UnixStream::connect(url).await
        }
        .map_err(|error| format!("the socket at {url} was not reached: {error}"))?;
        let (reader, writer) = tokio::io::split(stream);
        return start(
            StreamSource(reader),
            outbound(StreamSink(writer)),
            config,
            handlers,
            channels,
            None,
        )
        .await;
    }
    let request = request_for(url, config)?;
    let connector = crate::endpoint::connector(request.uri())?;
    let (stream, _) =
        tokio_tungstenite::connect_async_tls_with_config(request, None, false, connector)
            .await
            .map_err(|error| {
                format!(
                    "the peer at {} was not reached: {error}",
                    crate::endpoint::label(url, config.mode)
                )
            })?;
    let (writer, reader) = stream.split();
    start(
        SocketSource(reader),
        outbound(SocketSink(writer)),
        config,
        handlers,
        channels,
        tunnel,
    )
    .await
}

fn outbound(mut sink: impl FrameSink + 'static) -> Writer {
    let (outbound, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(message) = receiver.recv().await {
            if !sink.send(message).await {
                break;
            }
        }
    });
    Writer { outbound }
}

pub(crate) async fn connect_over(
    from_server: tokio::sync::mpsc::UnboundedReceiver<Message>,
    to_server: tokio::sync::mpsc::UnboundedSender<Message>,
    config: &RemoteConfig,
    handlers: ClientHandlers,
    channels: crate::channel::Channels,
) -> Result<Live, String> {
    start(
        crate::frames::ChannelSource(from_server),
        Writer {
            outbound: to_server,
        },
        config,
        handlers,
        channels,
        None,
    )
    .await
}

async fn start(
    mut source: impl crate::frames::FrameSource + 'static,
    writer: Writer,
    config: &RemoteConfig,
    handlers: ClientHandlers,
    channels: crate::channel::Channels,
    tunnel: Option<crate::tunnel::TunnelLease>,
) -> Result<Live, String> {
    let shared = Arc::new(Shared::new(channels));
    let capabilities = capabilities(&handlers.decider, &handlers.answerer);
    let reader = ReaderTask(tokio::spawn({
        let shared = shared.clone();
        let writer = writer.clone();
        async move {
            read_loop(
                &mut source,
                shared,
                writer,
                handlers.decider,
                handlers.answerer,
                handlers.cancellation,
            )
            .await;
        }
    }));
    let server = initialize(&shared, &writer, config, capabilities).await?;
    Ok(Live {
        _reader: reader,
        shared,
        writer,
        server,
        _tunnel: tunnel,
    })
}

/// What this client promises to answer, from the two things that answer it.
///
/// `approvalRequests` is not a setting and cannot disagree with reality: it
/// is whether a decider with a person behind it was composed. A client whose
/// decider is [`RejectAll`] says it does not answer, and the peer refuses
/// locally — one round trip fewer, and a true statement instead of a false
/// one.
fn capabilities(
    decider: &Arc<dyn ApprovalDecider>,
    answerer: &Arc<dyn QuestionAnswerer>,
) -> ClientCapabilities {
    ClientCapabilities {
        approval_requests: decider.answers(),
        user_questions: answerer.answers(),
    }
}

/// `initialize`, which every connection opens with: what this client
/// promises to answer, and what the server says it is.
async fn initialize(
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
    let result = request(
        shared,
        writer,
        protocol::method::METHOD_INITIALIZE,
        params,
        config,
    )
    .await?;
    let initialized: InitializeResult = serde_json::from_value(result)
        .map_err(|error| format!("the peer's initialize result was not understood: {error}"))?;
    if initialized.protocol_version != PROTOCOL_VERSION {
        return Err(format!(
            "unsupported server protocol {}, expected {PROTOCOL_VERSION}",
            initialized.protocol_version
        ));
    }
    Ok(ServerInfo {
        instance: initialized.instance,
        platform: initialized.platform,
        name: initialized.server_info.name,
        version: initialized.server_info.version,
    })
}

/// The handshake request for `url`, carrying the configured token as its
/// `Authorization` header. The credential is never a query parameter: a URL
/// reaches logs and proxy records, and a secret belongs nowhere near them.
fn request_for(
    url: &str,
    config: &RemoteConfig,
) -> Result<tokio_tungstenite::tungstenite::handshake::client::Request, String> {
    let parsed: tokio_tungstenite::tungstenite::http::Uri = url
        .parse()
        .map_err(|error| format!("invalid WebSocket endpoint: {error}"))?;
    let authority = parsed
        .authority()
        .map(|authority| authority.as_str().to_string())
        .ok_or_else(|| "the WebSocket endpoint names no host".to_string())?;
    if authority.contains('@') {
        return Err("configure endpoint credentials with the bearer token setting".into());
    }
    // A URL that names no path still makes a request for `/`; without this an
    // endpoint like `ws://host?token=x` would send no target at all.
    let path_and_query = parsed
        .path_and_query()
        .map(|path| path.as_str().to_string())
        .filter(|path| path.starts_with('/'))
        .unwrap_or_else(|| match parsed.query() {
            Some(query) => format!("/?{query}"),
            None => "/".to_string(),
        });
    let scheme = parsed.scheme_str().unwrap_or("ws");
    let uri: tokio_tungstenite::tungstenite::http::Uri =
        format!("{scheme}://{authority}{path_and_query}")
            .parse()
            .map_err(|error| format!("invalid WebSocket request: {error}"))?;
    let mut builder = tokio_tungstenite::tungstenite::handshake::client::Request::builder()
        .method("GET")
        .uri(uri)
        .header("Host", authority)
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header(
            "Sec-WebSocket-Key",
            tokio_tungstenite::tungstenite::handshake::client::generate_key(),
        );
    let token = config.resolved_token();
    if !token.is_empty() {
        builder = builder.header("Authorization", format!("Bearer {token}"));
    }
    builder
        .body(())
        .map_err(|error| format!("invalid WebSocket request: {error}"))
}

/// Sends a request and waits for its answer.
pub(crate) async fn request(
    shared: &Arc<Shared>,
    writer: &Writer,
    method: &str,
    params: Value,
    config: &RemoteConfig,
) -> Result<Value, String> {
    if let Some(reason) = shared.closed_reason() {
        return Err(format!("the peer connection is closed: {reason}"));
    }
    let wait_for_work = matches!(
        method,
        protocol::method::METHOD_SESSION_COMPACT
            | protocol::method::METHOD_SESSION_RECAP
            | protocol::method::METHOD_ADVISOR_CONSULT
            | protocol::method::METHOD_SESSION_TITLE_SUGGEST
            | protocol::method::METHOD_REVIEW_START
            | protocol::method::METHOD_REVIEW_CANCEL
    ) || (method == protocol::method::METHOD_SESSION_SHELL
        && params.get("turn").is_some_and(|turn| !turn.is_null()));
    let id = shared.next_request_id();
    let (sender, receiver) = oneshot::channel();
    shared.requests.lock().insert(id, sender);
    if let Err(error) = writer
        .send(serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
    {
        shared.requests.lock().remove(&id);
        return Err(error);
    }
    if wait_for_work {
        return receiver
            .await
            .map_err(|_| format!("the {method} request was abandoned"))?;
    }
    let timeout = Duration::from_secs(config.request_timeout_seconds.max(1));
    match tokio::time::timeout(timeout, receiver).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(format!("the {method} request was abandoned")),
        Err(_) => {
            shared.requests.lock().remove(&id);
            Err(format!(
                "the {method} request timed out after {} s",
                config.request_timeout_seconds
            ))
        }
    }
}

/// Reads frames until the peer closes or the plugin stops, answering what it
/// must and handing everything else to the subscribers.
async fn read_loop(
    source: &mut dyn crate::frames::FrameSource,
    shared: Arc<Shared>,
    writer: Writer,
    decider: Arc<dyn ApprovalDecider>,
    answerer: Arc<dyn QuestionAnswerer>,
    cancellation: hanafubuki_agent_foundation::cancellation::CancellationToken,
) {
    let mut decoder = FrameDecoder::default();
    // The token is the foundation's blocking primitive: it is polled on the
    // connection's own tick rather than awaited.
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if !cancellation.is_cancelled() {
                    continue;
                }
                shared.dismiss_questions();
                shared.fail_all("the plugin stopped");
                return;
            }
            message = source.next() => {
                let Some(message) = message else {
                    shared.dismiss_questions();
                    shared.fail_all("the peer closed the connection");
                    return;
                };
                let message = message;
                let chunk = match message {
                    Message::Text(text) => text.as_str().as_bytes().to_vec(),
                    Message::Binary(bytes) => bytes.to_vec(),
                    Message::Close(_) => {
                        shared.dismiss_questions();
                        shared.fail_all("the peer closed the connection");
                        return;
                    }
                    Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => continue,
                };
                for frame in decoder.push(&chunk) {
                    let Ok(text) = frame_text(frame) else {
                        continue;
                    };
                    let Ok(incoming) = serde_json::from_str::<protocol::IncomingFrame>(&text) else {
                        continue;
                    };
                    handle_frame(&incoming, &shared, &writer, &decider, &answerer);
                }
            }
        }
    }
}

fn handle_frame(
    frame: &protocol::IncomingFrame,
    shared: &Arc<Shared>,
    writer: &Writer,
    decider: &Arc<dyn ApprovalDecider>,
    answerer: &Arc<dyn QuestionAnswerer>,
) {
    if frame.is_response() {
        let Some(id) = frame.id.as_ref().and_then(Value::as_u64) else {
            return;
        };
        let Some(waiter) = shared.requests.lock().remove(&id) else {
            return;
        };
        let answer = match (&frame.error, &frame.result) {
            (Some(error), _) => Err(match error.code {
                Some(code) => format!("{} ({code})", error.message),
                None => error.message.clone(),
            }),
            (None, Some(result)) => Ok(result.clone()),
            (None, None) => Err("the peer answered without a result".to_string()),
        };
        let _ = waiter.send(answer);
        return;
    }
    if frame.is_request() {
        answer_request(frame, shared, writer, decider, answerer);
        return;
    }
    if let Some(event) = notification_event(frame) {
        // A driven session's watermark moves with the live events, so a
        // reconnect resumes from what was actually handed on: replaying them
        // would show the interface the same turn twice.
        if let RemoteEvent::SessionEvent { session_id, event } = &event {
            if let (Ok(session_id), Some(sequence)) = (
                session_id.parse::<u64>(),
                event.get("sequence").and_then(Value::as_u64),
            ) {
                shared.driven.lock().advance(session_id, sequence);
            }
        }
        let _ = shared.events.send(event);
    }
}

/// Serves the requests this server makes of its client, and refuses the rest
/// with "method not found". An approval with no decider is refused rather than
/// granted, so a client that never configured one cannot approve anything.
fn answer_request(
    frame: &protocol::IncomingFrame,
    shared: &Arc<Shared>,
    writer: &Writer,
    decider: &Arc<dyn ApprovalDecider>,
    answerer: &Arc<dyn QuestionAnswerer>,
) {
    let Some(id) = frame.id.as_ref() else {
        return;
    };
    let method = frame.method.as_deref().unwrap_or_default();
    match method {
        protocol::method::METHOD_APPROVAL_REQUEST => {
            let asked = frame.params.clone().and_then(|params| {
                serde_json::from_value::<protocol::ApprovalAskedParams>(params).ok()
            });
            // An approval this client cannot read is refused, never granted:
            // a malformed request must not become permission for whatever
            // asked it.
            let Some(asked) = asked else {
                let _ = writer.send(error_frame(
                    id,
                    protocol::RpcError::invalid_params("params", "the approval was not understood"),
                ));
                return;
            };
            let request = crate::event::ApprovalRequest {
                display_session_id: asked.display_session_id,
                expires_at_ms: asked.expires_at_ms,
                session_id: asked.session_id.to_string(),
                turn_id: asked.turn_id.clone(),
                generation: asked.generation,
                request_id: asked.request_id.clone(),
                action: asked.action,
                offers_allow_for_session: asked.offers_allow_for_session,
            };
            // Spawned, as a question is: the decision may wait for a person,
            // and the loop must go on serving the peer meanwhile. The peer
            // waits for the answer either way.
            let writer = writer.clone();
            let decider = decider.clone();
            drop(tokio::spawn(async move {
                let decision = decider.decide(&request).await;
                let answer = protocol::ApprovalAnswer {
                    session_id: asked.session_id,
                    turn_id: asked.turn_id,
                    generation: asked.generation,
                    request_id: asked.request_id,
                    decision,
                };
                if let Ok(params) = serde_json::to_value(answer) {
                    let _ = writer.send(notification_like(
                        protocol::method::METHOD_APPROVAL_ANSWER,
                        params,
                    ));
                }
            }));
        }
        protocol::method::METHOD_QUESTION_ASK => answer_question(frame, shared, writer, answerer),
        other => {
            let _ = writer.send(error_frame(id, protocol::RpcError::method_not_found(other)));
        }
    }
}

/// A frame the client sends that is not a request: the answers to the
/// server's approvals and questions travel as notifications, since the
/// server's request already carries the answer's destination.
fn notification_like(method: &str, params: Value) -> Value {
    serde_json::json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

/// A response frame carrying an error, for a request this client cannot
/// serve.
fn error_frame(id: &Value, error: protocol::RpcError) -> Value {
    serde_json::json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

/// Asks the answerer and sends the answer once it settles. A person takes
/// time, so the wait runs on its own task and the read loop keeps serving the
/// server.
fn answer_question(
    frame: &protocol::IncomingFrame,
    shared: &Arc<Shared>,
    writer: &Writer,
    answerer: &Arc<dyn QuestionAnswerer>,
) {
    let parsed = frame
        .params
        .clone()
        .and_then(|params| serde_json::from_value::<protocol::QuestionAskedParams>(params).ok());
    let Some(asked) = parsed else {
        return;
    };
    let request = crate::question::QuestionRequest {
        display_session_id: asked.display_session_id,
        request_id: asked.request_id.clone(),
        session_id: asked.session_id.to_string(),
        questions: asked.questions,
    };
    shared.questions.open(&asked.request_id);
    let shared = shared.clone();
    let writer = writer.clone();
    let answerer = answerer.clone();
    drop(tokio::spawn(async move {
        let outcome = answerer.answer(&request).await;
        // The server may have given up on the question while it was pending;
        // a late answer must not be sent.
        if !shared.questions.close(&request.request_id) {
            return;
        }
        let params = serde_json::json!({
            "sessionId": asked.session_id,
            "turnId": asked.turn_id,
            "generation": asked.generation,
            "requestId": asked.request_id,
            "answers": match &outcome {
                QuestionOutcome::Answered(answer) => Some(answer.clone()),
                QuestionOutcome::Cancelled => None,
            },
            "cancelled": matches!(outcome, QuestionOutcome::Cancelled),
        });
        let _ = writer.send(notification_like(
            protocol::method::METHOD_QUESTION_ANSWER,
            params,
        ));
    }));
}

/// The event a notification carries, or none for a method this plugin does
/// not carry.
fn notification_event(frame: &protocol::IncomingFrame) -> Option<RemoteEvent> {
    let method = frame.method.as_deref()?;
    let params = frame.params.clone()?;
    match method {
        protocol::method::METHOD_SESSION_EVENT => {
            let parsed: protocol::SessionEventParams = serde_json::from_value(params).ok()?;
            Some(RemoteEvent::SessionEvent {
                session_id: parsed.session_id.to_string(),
                event: parsed.event,
            })
        }
        protocol::method::METHOD_BACKGROUND_CHANGED => {
            let parsed: protocol::SessionIdParams = serde_json::from_value(params).ok()?;
            Some(RemoteEvent::BackgroundChanged {
                session_id: parsed.session_id.to_string(),
            })
        }
        protocol::method::METHOD_SESSION_STATUS => {
            let parsed: protocol::SessionStatusParams = serde_json::from_value(params).ok()?;
            Some(RemoteEvent::SessionStatus {
                session_id: parsed.session_id.to_string(),
                status: serde_json::to_value(parsed.status).unwrap_or(Value::Null),
            })
        }
        protocol::method::METHOD_SERVER_SHUTDOWN => Some(RemoteEvent::ServerShutdown {
            reason: params
                .get("reason")
                .and_then(Value::as_str)
                .map(str::to_string),
        }),
        protocol::method::METHOD_MENTION_MATCHES => Some(RemoteEvent::MentionMatches(
            serde_json::from_value(params).ok()?,
        )),
        protocol::method::METHOD_FS_CHANGED => {
            let watch_id = params.get("watchId")?.as_str()?.to_string();
            let changed_paths = params
                .get("changedPaths")
                .and_then(Value::as_array)
                .map(|paths| {
                    paths
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Some(RemoteEvent::FsChanged {
                watch_id,
                changed_paths,
            })
        }
        _ => None,
    }
}

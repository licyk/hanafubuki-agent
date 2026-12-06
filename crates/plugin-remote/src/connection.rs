//! One WebSocket connection to the peer: the write half, the requests
//! awaiting answers, and the read loop that routes frames to them, to the
//! approval decider, and to subscribers.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::{broadcast, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::config::RemoteConfig;
use crate::event::{ApprovalDecider, RemoteEvent, ServerInfo};
use crate::framing::{frame_text, FrameDecoder};
use crate::protocol;
use crate::question::{PendingQuestions, QuestionAnswerer, QuestionOutcome};

/// How many notifications a subscriber may fall behind before it loses the
/// oldest: a subscriber that cannot keep up misses events rather than
/// stalling the connection.
const EVENT_QUEUE: usize = 256;

/// What the read loop shares with the request side.
pub(crate) struct Shared {
    requests: Mutex<BTreeMap<u64, oneshot::Sender<Result<Value, String>>>>,
    events: broadcast::Sender<RemoteEvent>,
    questions: PendingQuestions,
    next_id: AtomicU64,
    closed: Mutex<Option<String>>,
}

impl Shared {
    pub(crate) fn new() -> Self {
        let (events, _) = broadcast::channel(EVENT_QUEUE);
        Self {
            requests: Mutex::new(BTreeMap::new()),
            events,
            questions: PendingQuestions::default(),
            next_id: AtomicU64::new(1),
            closed: Mutex::new(None),
        }
    }

    fn next_request_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// A subscription to the peer's notifications from now on.
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<RemoteEvent> {
        self.events.subscribe()
    }

    fn fail_all(&self, reason: &str) {
        let mut requests = self.requests.lock();
        for (_, waiter) in std::mem::take(&mut *requests) {
            let _ = waiter.send(Err(reason.to_string()));
        }
        *self.closed.lock() = Some(reason.to_string());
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
    pub(crate) shared: Arc<Shared>,
    pub(crate) writer: Writer,
    pub(crate) server: ServerInfo,
    /// The tunnel this connection runs through, whose lease is held for as
    /// long as the connection is: dropping the connection stops the ssh
    /// child once nothing else uses it.
    pub(crate) _tunnel: Option<crate::tunnel::TunnelLease>,
}

/// Opens `url`, runs `initialize`, and starts the read loop. `tunnel` is the
/// lease the connection is made through, if any.
pub(crate) async fn connect(
    url: &str,
    config: &RemoteConfig,
    decider: Arc<dyn ApprovalDecider>,
    answerer: Arc<dyn QuestionAnswerer>,
    cancellation: hanafubuki_agent_contracts::CancellationToken,
    tunnel: Option<crate::tunnel::TunnelLease>,
) -> Result<Live, String> {
    let url = endpoint_url(url, config);
    let (stream, _) = tokio_tungstenite::connect_async(url.as_str())
        .await
        .map_err(|error| format!("the peer at {url} was not reached: {error}"))?;
    let (mut sink, mut source) = stream.split();
    let (outbound, mut outbound_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();
    tokio::spawn(async move {
        while let Some(message) = outbound_rx.recv().await {
            if sink.send(message).await.is_err() {
                return;
            }
        }
    });
    let shared = Arc::new(Shared::new());
    let writer = Writer { outbound };

    {
        let shared = shared.clone();
        let writer = writer.clone();
        // The read loop runs until the peer closes or the token cancels; its
        // handle is dropped because nothing joins it.
        drop(tokio::spawn(async move {
            read_loop(&mut source, shared, writer, decider, answerer, cancellation).await;
        }));
    }

    let params = serde_json::to_value(protocol::InitializeParams {
        cwd: config.cwd.clone(),
        provider: config.provider.clone(),
        model: config.model.clone(),
        approval_requests: Some(config.approval_requests),
        reasoning_effort: config.reasoning_effort.clone(),
        max_tokens: config.max_tokens,
        capabilities: Some(protocol::Capabilities {
            user_questions: config.user_questions,
        }),
    })
    .map_err(|error| format!("the initialize parameters could not be encoded: {error}"))?;
    let result = request(&shared, &writer, protocol::INITIALIZE, params, config).await?;
    let initialized: protocol::InitializeResult = serde_json::from_value(result)
        .map_err(|error| format!("the peer's initialize result was not understood: {error}"))?;
    Ok(Live {
        shared,
        writer,
        server: ServerInfo {
            name: initialized.server_info.name,
            version: initialized.server_info.version,
        },
        _tunnel: tunnel,
    })
}

/// The endpoint with the token attached: the peer authenticates the query
/// parameter, so a token is part of the URL rather than a frame.
fn endpoint_url(url: &str, config: &RemoteConfig) -> String {
    let token = config.resolved_token();
    if token.is_empty() {
        return url.to_string();
    }
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}token={}", urlencode(&token))
}

/// Percent-encodes what cannot appear literally in a query value.
fn urlencode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(char::from(byte))
            }
            other => encoded.push_str(&format!("%{other:02X}")),
        }
    }
    encoded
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
    let id = shared.next_request_id();
    let (sender, receiver) = oneshot::channel();
    shared.requests.lock().insert(id, sender);
    if let Err(error) = writer.send(protocol::request(id, method, params)) {
        shared.requests.lock().remove(&id);
        return Err(error);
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
async fn read_loop<S>(
    source: &mut S,
    shared: Arc<Shared>,
    writer: Writer,
    decider: Arc<dyn ApprovalDecider>,
    answerer: Arc<dyn QuestionAnswerer>,
    cancellation: hanafubuki_agent_contracts::CancellationToken,
) where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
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
                let message = match message {
                    Ok(message) => message,
                    Err(error) => {
                        shared.dismiss_questions();
                        shared.fail_all(&format!("the connection failed: {error}"));
                        return;
                    }
                };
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
    // A withdrawal stops the question before the event reaches subscribers:
    // from here on any answer is late and must not be sent.
    if frame.method.as_deref() == Some(protocol::USER_QUESTION_CANCELLED) {
        if let Some(request_id) = frame
            .params
            .as_ref()
            .and_then(|params| params.get("requestId"))
            .and_then(Value::as_str)
        {
            shared.questions.close(request_id);
        }
    }
    if let Some(event) = notification_event(frame) {
        let _ = shared.events.send(event);
    }
}

/// Serves the requests this plugin understands, and refuses the rest with
/// "method not found". An approval with no decider is refused rather than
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
    let answer = match method {
        protocol::APPROVAL_REQUEST => {
            let decided = frame
                .params
                .clone()
                .and_then(|params| {
                    serde_json::from_value::<protocol::ApprovalRequestParams>(params).ok()
                })
                .map(|params| {
                    decider.decide(&crate::event::ApprovalRequest {
                        session_id: params.session_id,
                        tool_name: params.tool_name,
                        call_id: params.call_id,
                        reason: params.reason,
                    })
                })
                .unwrap_or(protocol::ApprovalOutcome::Rejected);
            let result = serde_json::to_value(protocol::ApprovalResult { outcome: decided })
                .unwrap_or_else(|_| serde_json::json!({ "outcome": "rejected" }));
            let _ = writer.send(protocol::response(id, result));
            return;
        }
        protocol::USER_QUESTION_ASK => {
            answer_question(frame, id, shared, writer, answerer);
            return;
        }
        other => protocol::error_response(id, -32601, &format!("unknown method {other}")),
    };
    let _ = writer.send(answer);
}

/// Asks the answerer and replies once it settles. A person takes time, so the
/// wait runs on its own task and the read loop keeps serving the peer, which
/// is what lets the peer withdraw the question while it is pending.
fn answer_question(
    frame: &protocol::IncomingFrame,
    id: &Value,
    shared: &Arc<Shared>,
    writer: &Writer,
    answerer: &Arc<dyn QuestionAnswerer>,
) {
    let parsed = frame
        .params
        .clone()
        .and_then(|params| serde_json::from_value::<protocol::UserQuestionAskParams>(params).ok());
    // An answer this plugin cannot read is dismissed rather than invented: a
    // malformed question must not turn into a grant of whatever asked it.
    let Some(params) = parsed else {
        let _ = writer.send(protocol::response(
            id,
            QuestionOutcome::Cancelled.to_result(),
        ));
        return;
    };
    let request = crate::question::QuestionRequest {
        request_id: params.request_id.clone(),
        session_id: params.session_id,
        questions: params.questions,
    };
    shared.questions.open(&params.request_id);
    let shared = shared.clone();
    let writer = writer.clone();
    let answerer = answerer.clone();
    let id = id.clone();
    drop(tokio::spawn(async move {
        let outcome = answerer.answer(&request).await;
        // The peer may have withdrawn the question while it was pending; its
        // withdrawal is the answer then, and a late one must not be sent.
        if shared.questions.close(&request.request_id) {
            let _ = writer.send(protocol::response(&id, outcome.to_result()));
        }
    }));
}

/// The event a notification carries, or none for a method this plugin does
/// not carry.
fn notification_event(frame: &protocol::IncomingFrame) -> Option<RemoteEvent> {
    let method = frame.method.as_deref()?;
    let params = frame.params.clone()?;
    match method {
        protocol::SESSION_EVENT => {
            let parsed: protocol::SessionEventParams = serde_json::from_value(params).ok()?;
            Some(RemoteEvent::SessionEvent {
                session_id: parsed.session_id,
                event: parsed.event,
            })
        }
        protocol::SESSION_STATUS => {
            let parsed: protocol::SessionStatusParams = serde_json::from_value(params).ok()?;
            Some(RemoteEvent::SessionStatus {
                session_id: parsed.session_id,
                status: parsed.status,
            })
        }
        protocol::SESSION_QUERY_COMPLETED => {
            let session_id = params.get("sessionId")?.as_str()?.to_string();
            Some(RemoteEvent::QueryCompleted {
                session_id,
                command_id: params
                    .get("commandId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                final_response: params.get("finalResponse").cloned(),
                finish_reason: params
                    .get("finishReason")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        }
        protocol::SUBAGENT_STARTED | protocol::SUBAGENT_FINISHED => {
            let parsed: protocol::SubagentParams = serde_json::from_value(params).ok()?;
            Some(RemoteEvent::Subagent {
                session_id: parsed.session_id,
                started: method == protocol::SUBAGENT_STARTED,
                subagent_id: parsed.subagent_id,
            })
        }
        protocol::USER_QUESTION_CANCELLED => {
            let parsed: protocol::UserQuestionCancelledParams =
                serde_json::from_value(params).ok()?;
            Some(RemoteEvent::UserQuestionCancelled {
                request_id: parsed.request_id,
                session_id: parsed.session_id,
            })
        }
        _ => None,
    }
}

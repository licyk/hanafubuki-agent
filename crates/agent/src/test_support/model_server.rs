//! A scripted model provider in the test process: a loopback HTTP server
//! that answers each request with the next event stream it was given
//! (Responses, Anthropic Messages or Chat Completions, for a provider of
//! that protocol), and keeps every request it received. An Anthropic
//! Messages request with tool blocks and no tools is answered with an error
//! instead, taking no answer, so a request that leaves out the tools its
//! history used is caught (whether the live API refuses it was not
//! checked); so is a Chat Completions request for a `deepseek-` model that
//! declares tools and holds an assistant message without its
//! `reasoning_content`, as DeepSeek's thinking mode refuses it. A server
//! given model listings ([`FakeServer::with_listings`]) answers `GET
//! …/models` with them instead, apart from the event streams. A server that
//! plays a stateless gateway ([`FakeServer::refusing`]) refuses native
//! structured output, and a forced tool when asked to, the same way. An
//! event stream holds at each [`HOLD`] in it until [`FakeServer::hold`] is
//! notified, so a test can look at what the stream so far shows.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// An SSE comment that holds the rest of an event stream until
/// [`FakeServer::hold`] is notified, once per hold.
pub const HOLD: &str = ": hold\n\n";

#[derive(Clone)]
pub struct CapturedRequest {
    pub method: String,
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// The answer to one `GET …/models`: its status and body, sent once
/// `release` is notified when it has one.
#[derive(Clone)]
pub struct FakeListing {
    pub status: u16,
    pub body: Vec<u8>,
    pub release: Option<Arc<tokio::sync::Notify>>,
}

impl FakeListing {
    /// A listing of `body` (a JSON document), sent at once.
    pub fn ok(body: &str) -> Self {
        Self {
            status: 200,
            body: body.as_bytes().to_vec(),
            release: None,
        }
    }

    /// A refusal with `status`, which the client does not retry when it
    /// is a client error.
    pub fn failing(status: u16) -> Self {
        Self {
            status,
            body: br#"{"error":{"message":"no models here"}}"#.to_vec(),
            release: None,
        }
    }

    /// This answer, sent only once `release` is notified.
    pub fn held(self, release: Arc<tokio::sync::Notify>) -> Self {
        Self {
            release: Some(release),
            ..self
        }
    }
}

/// What a gateway refuses ([`FakeServer::refusing`]), with a 400 that
/// takes no answer: native structured output (Responses' `text.format`,
/// Chat Completions' `response_format`) in the words a Responses-compatible
/// gateway was reported to use, and a forced tool (`tool_choice` naming
/// one) in illustrative ones.
#[derive(Clone, Copy, Default)]
pub struct GatewayRefusals {
    pub structured_output: bool,
    pub tool_choice: bool,
    /// It decodes `function` tools alone: a `custom` one is a 400.
    pub custom_tools: bool,
}

pub struct FakeServer {
    pub base_url: String,
    pub requests: Arc<Mutex<Vec<CapturedRequest>>>,
    /// The `GET …/models` requests a server with listings answered.
    pub listing_requests: Arc<Mutex<Vec<CapturedRequest>>>,
    /// Releases an event stream held at a [`HOLD`], one per notification.
    pub hold: Arc<tokio::sync::Notify>,
    pub task: tokio::task::JoinHandle<()>,
}

impl FakeServer {
    pub async fn start(responses: Vec<(Vec<u8>, Duration)>) -> Self {
        Self::with_listings(responses, Vec::new()).await
    }

    /// A server that refuses what `refusals` names and answers every other
    /// request with the next of `responses`.
    pub async fn refusing(responses: Vec<(Vec<u8>, Duration)>, refusals: GatewayRefusals) -> Self {
        Self::serve(responses, Vec::new(), refusals).await
    }

    /// A server that answers `GET …/models` with `listings`, in order, each
    /// on a task of its own (so one held does not hold the event streams),
    /// and every other request with the next of `responses`. Without
    /// listings, a listing request takes the next response, as any other.
    pub async fn with_listings(
        responses: Vec<(Vec<u8>, Duration)>,
        listings: Vec<FakeListing>,
    ) -> Self {
        Self::serve(responses, listings, GatewayRefusals::default()).await
    }

    async fn serve(
        responses: Vec<(Vec<u8>, Duration)>,
        listings: Vec<FakeListing>,
        refusals: GatewayRefusals,
    ) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let listing_requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let listed = listing_requests.clone();
        let hold = Arc::new(tokio::sync::Notify::new());
        let held = hold.clone();
        let task = tokio::spawn(async move {
            let mut responses = VecDeque::from(responses);
            let mut listings = VecDeque::from(listings);
            let routes_listings = !listings.is_empty();
            while !responses.is_empty() || !listings.is_empty() {
                let (mut stream, _) = listener.accept().await.unwrap();
                let request = read_request(&mut stream).await;
                let path = request.path.split('?').next().unwrap_or_default();
                if routes_listings && request.method == "GET" && path.ends_with("/models") {
                    listed.lock().unwrap().push(request);
                    if let Some(listing) = listings.pop_front() {
                        tokio::spawn(answer_listing(stream, listing));
                    }
                    continue;
                }
                let refusal = anthropic_refusal(&request)
                    .or_else(|| deepseek_refusal(&request))
                    .or_else(|| gateway_refusal(&request, refusals));
                captured.lock().unwrap().push(request);
                if let Some(error) = refusal {
                    let response = format!(
                        "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{error}",
                        error.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                    continue;
                }
                let Some((body, delay)) = responses.pop_front() else {
                    continue;
                };
                if body.starts_with(b"HTTP/1.1 ") {
                    let _ = stream.write_all(&body).await;
                    let _ = stream.shutdown().await;
                    continue;
                }
                let headers = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(headers.as_bytes()).await.unwrap();
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                write_holding(&mut stream, &body, &held).await;
                let _ = stream.shutdown().await;
            }
        });
        Self {
            base_url: format!("http://{address}/v1"),
            requests,
            listing_requests,
            hold,
            task,
        }
    }

    pub fn requests(&self) -> Vec<CapturedRequest> {
        self.requests.lock().unwrap().clone()
    }

    pub fn listing_requests(&self) -> Vec<CapturedRequest> {
        self.listing_requests.lock().unwrap().clone()
    }
}

/// Writes `body`, waiting for `hold` after each [`HOLD`] in it.
async fn write_holding(stream: &mut TcpStream, body: &[u8], hold: &tokio::sync::Notify) {
    let mut rest = body;
    while let Some(at) = rest
        .windows(HOLD.len())
        .position(|window| window == HOLD.as_bytes())
    {
        let (part, after) = rest.split_at(at + HOLD.len());
        let _ = stream.write_all(part).await;
        let _ = stream.flush().await;
        hold.notified().await;
        rest = after;
    }
    let _ = stream.write_all(rest).await;
    let _ = stream.flush().await;
}

async fn answer_listing(mut stream: TcpStream, listing: FakeListing) {
    if let Some(release) = listing.release {
        release.notified().await;
    }
    let head = format!(
        "HTTP/1.1 {} Fake\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        listing.status,
        listing.body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(&listing.body).await;
    let _ = stream.shutdown().await;
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn read_request(stream: &mut TcpStream) -> CapturedRequest {
    let mut bytes = Vec::new();
    let header_end = loop {
        let mut buffer = [0; 1024];
        let count = stream.read(&mut buffer).await.unwrap();
        bytes.extend_from_slice(&buffer[..count]);
        if let Some(position) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break position + 4;
        }
    };
    let head = std::str::from_utf8(&bytes[..header_end]).unwrap();
    let mut request_line = head.split(' ');
    let method = request_line.next().unwrap_or_default().to_string();
    let path = request_line.next().unwrap_or_default().to_string();
    let headers = head
        .split("\r\n")
        .skip(1)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (name, value) = line.split_once(':').unwrap();
            (name.to_ascii_lowercase(), value.trim().to_string())
        })
        .collect::<BTreeMap<_, _>>();
    let length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    while bytes.len() - header_end < length {
        let mut buffer = [0; 1024];
        let count = stream.read(&mut buffer).await.unwrap();
        bytes.extend_from_slice(&buffer[..count]);
    }
    CapturedRequest {
        method,
        path,
        headers,
        body: bytes[header_end..header_end + length].to_vec(),
    }
}

/// An Anthropic Messages error for a request whose history holds
/// `tool_use` or `tool_result` blocks but that declares no tools (the
/// message is the one reported for it, not checked against the live API).
/// Anthropic's refusals the fake answers as Anthropic does: tool blocks in a
/// request without tools, and, with manual thinking, a tool result after an
/// assistant message that does not start with a thinking block.
fn anthropic_refusal(request: &CapturedRequest) -> Option<String> {
    if !request.path.ends_with("/messages") {
        return None;
    }
    let body: serde_json::Value = serde_json::from_slice(&request.body).ok()?;
    if let Some(message) = manual_thinking_refusal(&body) {
        return Some(anthropic_error(message));
    }
    let declares_tools = body["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty());
    let has_tool_blocks = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|message| message["content"].as_array())
        .flatten()
        .any(|block| matches!(block["type"].as_str(), Some("tool_use" | "tool_result")));
    (has_tool_blocks && !declares_tools).then(|| {
        anthropic_error(
            "Requests which include `tool_use` or `tool_result` blocks must define tools.",
        )
    })
}

fn manual_thinking_refusal(body: &serde_json::Value) -> Option<&'static str> {
    if body["thinking"]["type"] != "enabled" {
        return None;
    }
    let messages = body["messages"].as_array()?;
    let continues_tools = messages.last()?["content"]
        .as_array()?
        .iter()
        .any(|block| block["type"] == "tool_result");
    let assistant = messages
        .iter()
        .rev()
        .find(|message| message["role"] == "assistant")?;
    let starts_thinking = matches!(
        assistant["content"][0]["type"].as_str(),
        Some("thinking" | "redacted_thinking")
    );
    (continues_tools && !starts_thinking).then_some(
        "messages.1.content.0.type: Expected `thinking` or `redacted_thinking`, but found `tool_use`. When `thinking` is enabled, a final `assistant` message must start with a thinking block.",
    )
}

/// DeepSeek's refusal, in thinking mode, of a request with tools whose
/// assistant message lacks the `reasoning_content` it came with ("If your
/// code does not correctly pass back `reasoning_content`, the API will
/// return a 400 error"; the wording here is illustrative). The fake takes
/// every assistant message to have thought, as DeepSeek's models do.
fn deepseek_refusal(request: &CapturedRequest) -> Option<String> {
    if !request.path.ends_with("/chat/completions") {
        return None;
    }
    let body: serde_json::Value = serde_json::from_slice(&request.body).ok()?;
    let thinking = body["model"]
        .as_str()
        .is_some_and(|model| model.starts_with("deepseek-"));
    let declares_tools = body["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty());
    let missing = body["messages"].as_array()?.iter().position(|message| {
        message["role"] == "assistant" && !message["reasoning_content"].is_string()
    })?;
    (thinking && declares_tools).then(|| {
        serde_json::json!({"error": {
            "message": format!("Missing `reasoning_content` field in the assistant message at message index {missing}."),
            "type": "invalid_request_error",
        }})
        .to_string()
    })
}

fn gateway_refusal(request: &CapturedRequest, refusals: GatewayRefusals) -> Option<String> {
    let body: serde_json::Value = serde_json::from_slice(&request.body).ok()?;
    let error = |message: &str| {
        serde_json::json!({"error": {"message": message, "code": "invalid_input"}}).to_string()
    };
    if refusals.structured_output
        && (body["text"]["format"].is_object() || body["response_format"].is_object())
    {
        return Some(error(
            "Structured output (`text.format`) is not supported by this stateless gateway.",
        ));
    }
    let custom = refusals
        .custom_tools
        .then(|| {
            body["tools"]
                .as_array()?
                .iter()
                .position(|tool| tool["type"] == "custom")
        })
        .flatten();
    if let Some(index) = custom {
        return Some(
            serde_json::json!({
                "error": {
                    "message": format!(
                        "Failed to deserialize the JSON body into the target type: \
                         tools[{index}].type: unknown variant `custom`, expected `function` or `namespace`"
                    ),
                    "code": "400",
                }
            })
            .to_string(),
        );
    }
    (refusals.tool_choice && body["tool_choice"].is_object()).then(|| {
        error("Forced tool calls (`tool_choice`) are not supported by this stateless gateway.")
    })
}

fn anthropic_error(message: &str) -> String {
    serde_json::json!({
        "type": "error",
        "error": {"type": "invalid_request_error", "message": message}
    })
    .to_string()
}

/// A whole HTTP response with `status` and the JSON `body`, which the fake
/// sends as it is, in place of an event stream.
pub fn http_error(status: u16, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} Error\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// An Anthropic Messages stream that thinks (`thinking`, signed with
/// `signature`) and then calls `name` with no input.
pub fn anthropic_thinking_tool_events(thinking: &str, signature: &str, name: &str) -> Vec<u8> {
    let thinking = serde_json::to_string(thinking).unwrap();
    let signature = serde_json::to_string(signature).unwrap();
    format!(
        concat!(
            "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"msg-think\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":1}}}}}}\n\n",
            "event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"thinking\",\"thinking\":\"\",\"signature\":\"\"}}}}\n\n",
            "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"thinking_delta\",\"thinking\":{thinking}}}}}\n\n",
            "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"signature_delta\",\"signature\":{signature}}}}}\n\n",
            "event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n",
            "event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":1,\"content_block\":{{\"type\":\"tool_use\",\"id\":\"toolu-think\",\"name\":\"{name}\",\"input\":{{}}}}}}\n\n",
            "event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":1}}\n\n",
            "event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"tool_use\"}},\"usage\":{{\"output_tokens\":5}}}}\n\n",
            "event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
        ),
        thinking = thinking,
        signature = signature,
        name = name,
    )
    .into_bytes()
}

/// A Chat Completions stream that thinks (`reasoning` under `field`) and
/// then calls `name` with no arguments as `call_id`.
pub fn chat_reasoning_tool_events(
    field: &str,
    reasoning: &str,
    call_id: &str,
    name: &str,
) -> Vec<u8> {
    chat_events(
        &[
            serde_json::json!({"role": "assistant", field: reasoning}),
            serde_json::json!({"tool_calls": [{
                "index": 0, "id": call_id, "type": "function",
                "function": {"name": name, "arguments": "{}"}
            }]}),
        ],
        "tool_calls",
    )
}

/// A Chat Completions stream that thinks (`reasoning` under `field`) and
/// then answers `text`, ending the turn.
pub fn chat_reasoning_answer_events(field: &str, reasoning: &str, text: &str) -> Vec<u8> {
    chat_events(
        &[
            serde_json::json!({"role": "assistant", field: reasoning}),
            serde_json::json!({"content": text}),
        ],
        "stop",
    )
}

fn chat_events(deltas: &[serde_json::Value], finish_reason: &str) -> Vec<u8> {
    let mut events = String::new();
    for (index, delta) in deltas.iter().enumerate() {
        let finish = (index + 1 == deltas.len()).then_some(finish_reason);
        let chunk = serde_json::json!({
            "id": "chat-1",
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
        });
        events.push_str(&format!("data: {chunk}\n\n"));
    }
    events.push_str("data: {\"id\":\"chat-1\",\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5}}\n\ndata: [DONE]\n\n");
    events.into_bytes()
}

/// An Anthropic Messages stream: one text answer that ends the turn.
pub fn anthropic_assistant_events(text: &str) -> Vec<u8> {
    let text = serde_json::to_string(text).unwrap();
    format!(
        concat!(
            "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"msg-text\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":1}}}}}}\n\n",
            "event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"text\",\"text\":\"\"}}}}\n\n",
            "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":{text}}}}}\n\n",
            "event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n",
            "event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"end_turn\"}},\"usage\":{{\"output_tokens\":5}}}}\n\n",
            "event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
        ),
        text = text,
    )
    .into_bytes()
}

/// An Anthropic Messages stream: one call of `name` with `input` (a JSON
/// object).
pub fn anthropic_tool_events(name: &str, input: &str) -> Vec<u8> {
    let input = serde_json::to_string(input).unwrap();
    format!(
        concat!(
            "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"msg-tool\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":1}}}}}}\n\n",
            "event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"tool_use\",\"id\":\"toolu-1\",\"name\":\"{name}\",\"input\":{{}}}}}}\n\n",
            "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"input_json_delta\",\"partial_json\":{input}}}}}\n\n",
            "event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n",
            "event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"tool_use\"}},\"usage\":{{\"output_tokens\":5}}}}\n\n",
            "event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
        ),
        name = name,
        input = input,
    )
    .into_bytes()
}

pub fn tool_events(name: &str, arguments: &str) -> Vec<u8> {
    format!(
        concat!(
            "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp-tool\"}}}}\n\n",
            "data: {{\"type\":\"response.output_item.added\",\"item\":{{\"type\":\"function_call\",\"id\":\"tool-item\"}}}}\n\n",
            "data: {{\"type\":\"response.output_item.done\",\"item\":{{\"type\":\"function_call\",\"id\":\"tool-item\",\"call_id\":\"call-tool\",\"name\":\"{name}\",\"arguments\":{arguments:?}}}}}\n\n",
            "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp-tool\",\"end_turn\":false}}}}\n\n"
        ),
        name = name,
        arguments = arguments,
    )
    .into_bytes()
}

pub fn namespace_tool_events(namespace: &str, name: &str, arguments: &str) -> Vec<u8> {
    format!(
        concat!(
            "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp-mcp-tool\"}}}}\n\n",
            "data: {{\"type\":\"response.output_item.added\",\"item\":{{\"type\":\"function_call\",\"id\":\"mcp-tool-item\",\"namespace\":{namespace:?},\"name\":{name:?}}}}}\n\n",
            "data: {{\"type\":\"response.output_item.done\",\"item\":{{\"type\":\"function_call\",\"id\":\"mcp-tool-item\",\"call_id\":\"mcp-call-1\",\"namespace\":{namespace:?},\"name\":{name:?},\"arguments\":{arguments:?}}}}}\n\n",
            "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp-mcp-tool\",\"end_turn\":false}}}}\n\n"
        ),
        namespace = namespace,
        name = name,
        arguments = arguments,
    )
    .into_bytes()
}

pub fn tool_search_events(query: &str) -> Vec<u8> {
    format!(
        concat!(
            "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp-tool-search\"}}}}\n\n",
            "data: {{\"type\":\"response.output_item.added\",\"item\":{{\"type\":\"tool_search_call\",\"id\":\"search-item\",\"call_id\":\"search-call-1\",\"execution\":\"client\",\"arguments\":{{\"query\":{query:?}}}}}}}\n\n",
            "data: {{\"type\":\"response.output_item.done\",\"item\":{{\"type\":\"tool_search_call\",\"call_id\":\"search-call-1\",\"execution\":\"client\",\"arguments\":{{\"query\":{query:?}}}}}}}\n\n",
            "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp-tool-search\",\"end_turn\":false}}}}\n\n"
        ),
        query = query,
    )
    .into_bytes()
}

/// A reasoning item whose summary streams, then a tool call.
pub fn reasoning_tool_events(summary: &str, name: &str, arguments: &str) -> Vec<u8> {
    format!(
        concat!(
            "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp-reasoning-tool\"}}}}\n\n",
            "data: {{\"type\":\"response.output_item.added\",\"item\":{{\"type\":\"reasoning\",\"id\":\"reason-tool\",\"summary\":[]}}}}\n\n",
            "data: {{\"type\":\"response.reasoning_summary_text.delta\",\"item_id\":\"reason-tool\",\"summary_index\":0,\"delta\":{summary:?}}}\n\n",
            "data: {{\"type\":\"response.output_item.done\",\"item\":{{\"type\":\"reasoning\",\"id\":\"reason-tool\",\"summary\":[{{\"type\":\"summary_text\",\"text\":{summary:?}}}]}}}}\n\n",
            "data: {{\"type\":\"response.output_item.added\",\"item\":{{\"type\":\"function_call\",\"id\":\"tool-item\"}}}}\n\n",
            "data: {{\"type\":\"response.output_item.done\",\"item\":{{\"type\":\"function_call\",\"id\":\"tool-item\",\"call_id\":\"call-tool\",\"name\":\"{name}\",\"arguments\":{arguments:?}}}}}\n\n",
            "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp-reasoning-tool\",\"end_turn\":false}}}}\n\n"
        ),
        summary = summary,
        name = name,
        arguments = arguments,
    )
    .into_bytes()
}

/// A reasoning item whose summary streams, then the final answer.
pub fn reasoning_answer_events(summary: &str, text: &str) -> Vec<u8> {
    format!(
        concat!(
            "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp-reasoning-final\"}}}}\n\n",
            "data: {{\"type\":\"response.output_item.added\",\"item\":{{\"type\":\"reasoning\",\"id\":\"reason-final\",\"summary\":[]}}}}\n\n",
            "data: {{\"type\":\"response.reasoning_summary_text.delta\",\"item_id\":\"reason-final\",\"summary_index\":0,\"delta\":{summary:?}}}\n\n",
            "data: {{\"type\":\"response.output_item.done\",\"item\":{{\"type\":\"reasoning\",\"id\":\"reason-final\",\"summary\":[{{\"type\":\"summary_text\",\"text\":{summary:?}}}]}}}}\n\n",
            "data: {{\"type\":\"response.output_item.added\",\"item\":{{\"type\":\"message\",\"id\":\"message\",\"phase\":\"final_answer\"}}}}\n\n",
            "data: {{\"type\":\"response.output_text.delta\",\"item_id\":\"message\",\"delta\":{text:?}}}\n\n",
            "data: {{\"type\":\"response.output_item.done\",\"item\":{{\"type\":\"message\",\"id\":\"message\",\"phase\":\"final_answer\",\"content\":[{{\"type\":\"output_text\",\"text\":{text:?}}}]}}}}\n\n",
            "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp-reasoning-final\",\"end_turn\":true}}}}\n\n"
        ),
        summary = summary,
        text = text,
    )
    .into_bytes()
}

/// A reasoning item whose summary streams, then the final answer, as the
/// Responses API may send them: the reasoning item's done after the
/// answer's text started. The stream holds ([`HOLD`]) after the summary and
/// after the answer's text.
pub fn late_reasoning_answer_events(summary: &str, text: &str) -> Vec<u8> {
    format!(
        concat!(
            "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp-late-reasoning\"}}}}\n\n",
            "data: {{\"type\":\"response.output_item.added\",\"item\":{{\"type\":\"reasoning\",\"id\":\"reason-late\",\"summary\":[]}}}}\n\n",
            "data: {{\"type\":\"response.reasoning_summary_text.delta\",\"item_id\":\"reason-late\",\"summary_index\":0,\"delta\":{summary:?}}}\n\n",
            "{hold}",
            "data: {{\"type\":\"response.output_item.added\",\"item\":{{\"type\":\"message\",\"id\":\"message\",\"phase\":\"final_answer\"}}}}\n\n",
            "data: {{\"type\":\"response.output_text.delta\",\"item_id\":\"message\",\"delta\":{text:?}}}\n\n",
            "{hold}",
            "data: {{\"type\":\"response.output_item.done\",\"item\":{{\"type\":\"reasoning\",\"id\":\"reason-late\",\"summary\":[{{\"type\":\"summary_text\",\"text\":{summary:?}}}]}}}}\n\n",
            "data: {{\"type\":\"response.output_item.done\",\"item\":{{\"type\":\"message\",\"id\":\"message\",\"phase\":\"final_answer\",\"content\":[{{\"type\":\"output_text\",\"text\":{text:?}}}]}}}}\n\n",
            "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp-late-reasoning\",\"end_turn\":true}}}}\n\n"
        ),
        summary = summary,
        text = text,
        hold = HOLD,
    )
    .into_bytes()
}

/// One response calling each `(call id, tool, arguments)` in order.
pub fn tool_calls_events(calls: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut events = String::new();
    let mut event = |value: serde_json::Value| events.push_str(&format!("data: {value}\n\n"));
    event(serde_json::json!({ "type": "response.created", "response": { "id": "resp-calls" } }));
    for (index, (call_id, name, arguments)) in calls.iter().enumerate() {
        let id = format!("call-item-{index}");
        event(serde_json::json!({
            "type": "response.output_item.added",
            "item": { "type": "function_call", "id": id }
        }));
        event(serde_json::json!({
            "type": "response.output_item.done",
            "item": {
                "type": "function_call", "id": id, "call_id": call_id,
                "name": name, "arguments": arguments
            }
        }));
    }
    event(serde_json::json!({
        "type": "response.completed",
        "response": { "id": "resp-calls", "end_turn": false }
    }));
    events.into_bytes()
}

pub fn assistant_events(text: &str) -> Vec<u8> {
    format!(
        concat!(
            "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp-final\"}}}}\n\n",
            "data: {{\"type\":\"response.output_item.added\",\"item\":{{\"type\":\"message\",\"id\":\"message\",\"phase\":\"final_answer\"}}}}\n\n",
            "data: {{\"type\":\"response.output_text.delta\",\"item_id\":\"message\",\"delta\":{text:?}}}\n\n",
            "data: {{\"type\":\"response.output_text.done\",\"item_id\":\"message\",\"text\":{text:?}}}\n\n",
            "data: {{\"type\":\"response.output_item.done\",\"item\":{{\"type\":\"message\",\"id\":\"message\",\"phase\":\"final_answer\",\"content\":[{{\"type\":\"output_text\",\"text\":{text:?}}}]}}}}\n\n",
            "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp-final\",\"end_turn\":true}}}}\n\n"
        ),
        text = text,
    )
    .into_bytes()
}

/// `events` (an answer's) with the provider's count of the request's input tokens.
pub fn with_input_tokens(events: Vec<u8>, input_tokens: u64) -> Vec<u8> {
    String::from_utf8(events)
        .unwrap()
        .replace(
            "\"end_turn\":",
            &format!(
                "\"usage\":{{\"input_tokens\":{input_tokens},\"output_tokens\":1}},\"end_turn\":"
            ),
        )
        .into_bytes()
}

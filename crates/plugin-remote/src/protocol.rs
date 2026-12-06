//! The deepseek-harness SDK wire contract: JSON-RPC 2.0 method names and the
//! payload shapes this plugin speaks. The peer owns the meaning; these types
//! only carry it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const INITIALIZE: &str = "initialize";
pub(crate) const SESSION_PROMPT: &str = "session/prompt";
pub(crate) const SESSION_QUERY: &str = "session/query";
pub(crate) const SESSION_RESUME: &str = "session/resume";
pub(crate) const SESSION_WAIT: &str = "session/wait";
pub(crate) const WORKING_DIRECTORY_GET: &str = "session/working-directory/get";
pub(crate) const WORKING_DIRECTORY_SET: &str = "session/working-directory/set";
pub(crate) const SHUTDOWN: &str = "shutdown";
pub(crate) const APPROVAL_REQUEST: &str = "approval/request";
pub(crate) const USER_QUESTION_ASK: &str = "user-question/ask";
pub(crate) const SESSION_EVENT: &str = "session.event";
pub(crate) const SESSION_STATUS: &str = "session.status";
pub(crate) const SESSION_QUERY_COMPLETED: &str = "session.query.completed";
pub(crate) const SUBAGENT_STARTED: &str = "subagent.started";
pub(crate) const SUBAGENT_FINISHED: &str = "subagent.finished";
pub(crate) const USER_QUESTION_CANCELLED: &str = "user-question.cancelled";

/// How much of a frame an error message quotes. The message is retained by the
/// caller and written to logs, and an unknown reply's payload is unbounded.
const FRAME_SNIPPET_CHARS: usize = 256;

/// `initialize` params. `cwd`, `provider` and `model` are required by the
/// peer: it opens its runtime on them before it serves a session.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InitializeParams {
    pub(crate) cwd: String,
    pub(crate) provider: String,
    pub(crate) model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) approval_requests: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) capabilities: Option<Capabilities>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Capabilities {
    pub(crate) user_questions: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InitializeResult {
    pub(crate) server_info: ServerInfo,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ServerInfo {
    pub(crate) name: String,
    pub(crate) version: String,
}

/// One block of a prompt. Only text is carried today; the peer's other kinds
/// are left for the caller that can supply them.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(crate) enum ContentBlock {
    Text { text: String },
}

/// `session/prompt` and `session/query` take the same params: the second
/// additionally routes a native command, which is what the answer reveals.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionInputParams<'a> {
    pub(crate) session_id: &'a str,
    pub(crate) content_blocks: Vec<ContentBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) time_zone: Option<&'a str>,
}

/// The peer's enqueue receipt: the prompt is accepted, not finished.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PromptResult {
    pub(crate) message_id: String,
}

/// What a query settled as: an ordinary prompt queued, or a native command
/// that ran. The command's execution is left as the peer wrote it, since the
/// peer owns its shape and adds kinds.
#[derive(Clone, Debug, PartialEq)]
pub enum QueryOutcome {
    /// The input was an ordinary prompt, queued under this message id.
    Prompt { message_id: String },
    /// The input was a native command; `execution` is the peer's report.
    Command { execution: Value },
}

impl QueryOutcome {
    /// Reads the peer's answer, refusing one whose kind this plugin does not
    /// know rather than guessing which half it is.
    pub(crate) fn decode(result: &Value) -> Result<Self, String> {
        let snippet = frame_snippet(result);
        match result.get("kind").and_then(Value::as_str) {
            Some("prompt") => match result.get("messageId").and_then(Value::as_str) {
                Some(message_id) => Ok(Self::Prompt {
                    message_id: message_id.to_string(),
                }),
                None => Err(format!(
                    "the peer's query answer named a prompt without a messageId: {snippet}"
                )),
            },
            Some("command") => match result.get("execution") {
                Some(execution) => Ok(Self::Command {
                    execution: execution.clone(),
                }),
                None => Err(format!(
                    "the peer's query answer named a command without an execution: {snippet}"
                )),
            },
            Some(other) => Err(format!(
                "the peer's query answer has an unknown kind `{other}`: {snippet}"
            )),
            None => Err(format!("the peer's query answer named no kind: {snippet}")),
        }
    }
}

/// A frame as much of it as an error message quotes.
fn frame_snippet(frame: &Value) -> String {
    let text = frame.to_string();
    match text.char_indices().nth(FRAME_SNIPPET_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionResumeParams<'a> {
    pub(crate) session_id: &'a str,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionIdParams<'a> {
    pub(crate) session_id: &'a str,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkingDirectorySetParams<'a> {
    pub(crate) session_id: &'a str,
    pub(crate) path: &'a str,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct WorkingDirectoryResult {
    pub(crate) cwd: Option<String>,
}

/// `approval/request` params: the peer asks the client to decide.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApprovalRequestParams {
    pub(crate) session_id: String,
    pub(crate) tool_name: String,
    pub(crate) call_id: Option<String>,
    pub(crate) reason: Option<String>,
}

/// The only outcomes the peer accepts. `allowed-once` grants one operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalOutcome {
    AllowedOnce,
    Rejected,
    Cancelled,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ApprovalResult {
    pub(crate) outcome: ApprovalOutcome,
}

/// `user-question/ask` params: the peer asks a person to answer. The questions
/// are carried as the peer wrote them, including intents and presentation
/// detail this plugin does not interpret.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UserQuestionAskParams {
    pub(crate) request_id: String,
    pub(crate) session_id: String,
    pub(crate) questions: Value,
}

/// `user-question.cancelled` params: the peer stopped waiting for an answer.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UserQuestionCancelledParams {
    pub(crate) request_id: String,
    pub(crate) session_id: Option<String>,
}

/// A notification's params, as this plugin reads them. The runtime reports
/// every session's events, so the session id is what a subscriber filters on.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionEventParams {
    pub(crate) session_id: String,
    pub(crate) event: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionStatusParams {
    pub(crate) session_id: String,
    pub(crate) status: Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubagentParams {
    pub(crate) session_id: String,
    pub(crate) subagent_id: Option<String>,
}

/// A JSON-RPC frame, as much of it as this plugin must tell apart.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct IncomingFrame {
    pub(crate) id: Option<Value>,
    pub(crate) method: Option<String>,
    #[serde(default)]
    pub(crate) params: Option<Value>,
    #[serde(default)]
    pub(crate) result: Option<Value>,
    #[serde(default)]
    pub(crate) error: Option<JsonRpcError>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct JsonRpcError {
    pub(crate) code: Option<i64>,
    pub(crate) message: String,
}

impl IncomingFrame {
    /// A request from the peer: it has both an id and a method.
    pub(crate) fn is_request(&self) -> bool {
        self.id.is_some() && self.method.is_some()
    }

    /// A response to one of this plugin's requests.
    pub(crate) fn is_response(&self) -> bool {
        self.id.is_some() && self.method.is_none()
    }
}

/// A request frame the client sends.
pub(crate) fn request(id: u64, method: &str, params: Value) -> Value {
    serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

/// A response frame the client sends to a peer request.
pub(crate) fn response(id: &Value, result: Value) -> Value {
    serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// The error frame for a peer request this plugin cannot serve.
pub(crate) fn error_response(id: &Value, code: i64, message: &str) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

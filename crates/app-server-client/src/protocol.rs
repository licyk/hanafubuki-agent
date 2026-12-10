//! The wire contract: this repository's own app-server protocol, which
//! `hanafubuki-agent app-server` serves and another installation of this
//! Agent speaks. The methods and the payloads are declared once, in
//! `hanafubuki-agent-app-server-protocol`, so a rename breaks both sides at
//! compile time rather than at a connection.
//!
//! This module adds only what a *client* needs beyond those declarations:
//! the frames it sends, and the answer shapes it reads.

use serde_json::Value;

pub(crate) use hanafubuki_agent_app_server_protocol::error::RpcError;
pub(crate) use hanafubuki_agent_app_server_protocol::method;
pub(crate) use hanafubuki_agent_app_server_protocol::payload::ApprovalDecision;
pub(crate) use hanafubuki_agent_app_server_protocol::payload::{
    ApprovalAnswer, ApprovalRequest as ApprovalAskedParams, ContentBlock, SessionEventParams,
    SessionIdParams, SessionStatusParams, SessionWorkingDirectorySetParams,
};

/// How much of a frame an error message quotes: the message is retained by
/// the caller and written to logs, and an unknown reply's payload is
/// unbounded.
const FRAME_SNIPPET_CHARS: usize = 256;

/// `question/ask`, as this client reads it. The questions are carried as the
/// server wrote them, including presentation detail this plugin does not
/// interpret.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QuestionAskedParams {
    pub(crate) session_id: u64,
    pub(crate) turn_id: String,
    pub(crate) generation: u64,
    pub(crate) request_id: String,
    pub(crate) questions: Value,
}

/// What `session/working-directory/get` answers.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkingDirectoryResult {
    pub(crate) cwd: Option<String>,
}

/// A frame as much of it as an error message quotes.
pub(crate) fn snippet(frame: &Value) -> String {
    let text = frame.to_string();
    match text.char_indices().nth(FRAME_SNIPPET_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// A JSON-RPC frame, as much of it as this plugin must tell apart.
#[derive(Clone, Debug, serde::Deserialize)]
pub(crate) struct IncomingFrame {
    pub(crate) id: Option<Value>,
    pub(crate) method: Option<String>,
    #[serde(default)]
    pub(crate) params: Option<Value>,
    #[serde(
        default,
        deserialize_with = "hanafubuki_agent_app_server_protocol::frame::present_result"
    )]
    pub(crate) result: Option<Value>,
    #[serde(default)]
    pub(crate) error: Option<JsonRpcError>,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub(crate) struct JsonRpcError {
    pub(crate) code: Option<i64>,
    pub(crate) message: String,
}

impl IncomingFrame {
    /// A request from the server: it has both an id and a method, and this
    /// client answers it.
    pub(crate) fn is_request(&self) -> bool {
        self.id.is_some() && self.method.is_some()
    }

    /// A response to one of this client's requests.
    pub(crate) fn is_response(&self) -> bool {
        self.id.is_some() && self.method.is_none()
    }
}

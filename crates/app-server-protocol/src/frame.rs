//! The frames: JSON-RPC 2.0 objects, one to a line, and the codec that
//! turns a byte stream into them.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::RpcError;

/// The id a request carries and its response answers. A number or a string,
/// as JSON-RPC allows; this repository's clients use numbers.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Number(i64),
    Text(String),
}

/// One frame of the protocol.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Frame {
    /// A call that is answered.
    Request {
        jsonrpc: Version,
        id: RequestId,
        method: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        params: Option<Value>,
    },
    /// A call that is not answered.
    Notification {
        jsonrpc: Version,
        method: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        params: Option<Value>,
    },
    /// A request's outcome: exactly one of `result` and `error`.
    Response {
        jsonrpc: Version,
        id: RequestId,
        #[serde(
            default,
            deserialize_with = "present_result",
            skip_serializing_if = "Option::is_none"
        )]
        result: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<RpcError>,
    },
}

/// The protocol's version marker, which every frame carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Version(());

impl Version {
    pub fn new() -> Self {
        Self(())
    }

    fn marker() -> &'static str {
        "2.0"
    }
}

impl Serialize for Version {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(Self::marker())
    }
}

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        if text == Self::marker() {
            Ok(Self::new())
        } else {
            Err(serde::de::Error::custom(format!(
                "a frame says `{text}`, and this protocol is {}",
                Self::marker()
            )))
        }
    }
}

impl Frame {
    pub fn request(id: RequestId, method: &str, params: Option<Value>) -> Self {
        Self::Request {
            jsonrpc: Version::new(),
            id,
            method: method.to_string(),
            params,
        }
    }

    pub fn notification(method: &str, params: Option<Value>) -> Self {
        Self::Notification {
            jsonrpc: Version::new(),
            method: method.to_string(),
            params,
        }
    }

    pub fn response(id: RequestId, result: Value) -> Self {
        Self::Response {
            jsonrpc: Version::new(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn error(id: RequestId, error: RpcError) -> Self {
        Self::Response {
            jsonrpc: Version::new(),
            id,
            result: None,
            error: Some(error),
        }
    }

    /// The method a request or a notification names.
    pub fn method_name(&self) -> Option<&str> {
        match self {
            Self::Request { method, .. } | Self::Notification { method, .. } => Some(method),
            Self::Response { .. } => None,
        }
    }

    /// The params a request or a notification carries, which a method
    /// without any leaves out.
    pub fn params(&self) -> Option<&Value> {
        match self {
            Self::Request { params, .. } | Self::Notification { params, .. } => params.as_ref(),
            Self::Response { .. } => None,
        }
    }

    /// This frame as one line: the JSON object, then a newline. A frame is
    /// never split across lines, so the newline is the only separator.
    pub fn to_line(&self) -> Result<String, String> {
        let mut line = serde_json::to_string(self)
            .map_err(|error| format!("the frame could not be encoded: {error}"))?;
        line.push('\n');
        Ok(line)
    }
}

/// Turns a byte stream into frames: bytes arrive in whatever pieces the
/// transport gives them, so a partial frame is kept until its newline
/// arrives, and a frame's bytes are decoded only once they are all there,
/// which also keeps a UTF-8 sequence that straddles a read from splitting.
#[derive(Default)]
pub struct LineDecoder {
    pending: Vec<u8>,
}

impl LineDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The frames `bytes` completed, in order. A line that is not a frame is
    /// skipped with its reason, since a peer that sent one frame this side
    /// cannot read may still send frames it can.
    pub fn push(&mut self, bytes: &[u8]) -> (Vec<Frame>, Vec<String>) {
        self.pending.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut skipped = Vec::new();
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line = self.pending.drain(..=end).collect::<Vec<_>>();
            let line = &line[..line.len() - 1];
            let text = String::from_utf8_lossy(line);
            let text = text.trim_end_matches('\r');
            if text.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Frame>(text) {
                Ok(frame) => frames.push(frame),
                Err(error) => skipped.push(format!("a frame was not understood: {error}")),
            }
        }
        (frames, skipped)
    }

    /// Whether a frame was started and not finished: a peer that stopped
    /// mid-frame left this behind.
    pub fn has_partial(&self) -> bool {
        !self.pending.is_empty()
    }

    /// How many bytes of the frame being assembled have arrived, so a
    /// carrier that caps a frame's size can refuse one before it is whole.
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }
}

/// JSON-RPC permits an explicit null result; only an omitted member is absent.
pub fn present_result<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

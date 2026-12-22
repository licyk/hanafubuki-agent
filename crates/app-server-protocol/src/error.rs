//! The protocol's errors: JSON-RPC's own codes where one fits, and one of
//! this repository's for a version the two sides do not share.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A method does not exist.
pub const METHOD_NOT_FOUND: i64 = -32601;
/// The parameters are not what the method takes; `data` names the field.
pub const INVALID_PARAMS: i64 = -32602;
/// The method failed; `message` says how.
pub const INTERNAL_ERROR: i64 = -32603;
/// One side's protocol version is not the other's; `data` gives both, so a
/// client can say which side to upgrade rather than guess.
pub const INCOMPATIBLE_VERSION: i64 = -32010;

/// The transport did not grant permission for this operation.
pub const NOT_AUTHORIZED: i64 = -32011;

/// A saved session exists but could not be activated.
pub const SESSION_RECOVERY_FAILED: i64 = -32012;

/// The operation is supported but the serving plugin is unavailable.
pub const FEATURE_UNAVAILABLE: i64 = -32013;

/// The identified turn refused this input before execution.
pub const INPUT_NOT_ACCEPTED: i64 = -32014;
/// An operation of the turn ended through the turn's cancellation token.
pub const OPERATION_CANCELLED: i64 = -32015;

/// Another connection holds exclusive control of the session; this one may
/// only read it.
pub const SESSION_READ_ONLY: i64 = -32016;

/// The protocol version this crate speaks. A connection whose two sides
/// disagree fails `initialize` with [`INCOMPATIBLE_VERSION`] instead of
/// decoding payloads that mean different things.
pub const PROTOCOL_VERSION: u32 = 2;

/// The peer protocol reported by a failed version negotiation.
pub fn advertised_protocol(code: Option<i64>, data: Option<&Value>) -> Option<u32> {
    if code != Some(INCOMPATIBLE_VERSION) {
        return None;
    }
    u32::try_from(data?.get("serverVersion")?.as_u64()?).ok()
}

/// An error in a response, as JSON-RPC shapes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// A parameter the method does not accept, `field` named so the caller
    /// can fix it without reading this side's source.
    pub fn invalid_params(field: &str, why: impl Into<String>) -> Self {
        Self {
            code: INVALID_PARAMS,
            message: format!("`{field}`: {}", why.into()),
            data: Some(Value::String(field.to_string())),
        }
    }

    pub fn method_not_found(method: &str) -> Self {
        Self::new(METHOD_NOT_FOUND, format!("there is no method `{method}`"))
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(INTERNAL_ERROR, message)
    }

    /// The two sides do not share a protocol version.
    pub fn incompatible_version(server: u32, client: Option<u32>) -> Self {
        Self {
            code: INCOMPATIBLE_VERSION,
            message: format!(
                "this server speaks protocol version {server}, and the client {}",
                match client {
                    Some(version) => format!("speaks {version}"),
                    None => "named none".to_string(),
                }
            ),
            data: Some(serde_json::json!({
                "serverVersion": server,
                "clientVersion": client,
            })),
        }
    }
}

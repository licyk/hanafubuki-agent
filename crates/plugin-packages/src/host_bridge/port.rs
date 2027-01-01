//! Async host bridge port implemented by the Agent facade (`hanafubuki-agent`).
//!
//! Keeps `hanafubuki-agent-plugin-packages` decoupled from the kernel and facade
//! while giving v2 HTTP/WS extensions and WASM guests full read/write access to
//! the Agent's service methods.

use std::future::Future;
use std::pin::Pin;

use hanafubuki_agent_contracts::extensions::{ContributionSnapshot, NotifyLevel};
use serde_json::Value;

pub type BridgeFuture<'a> = Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;

/// Full read/write RPC bridge from extensions into the hosting Agent instance.
pub trait HostBridgePort: Send + Sync {
    fn call<'a>(&'a self, plugin_id: &'a str, method: &'a str, params: Value) -> BridgeFuture<'a>;
}

/// Async callback invoked whenever an extension submits a dynamic contribution snapshot.
pub trait ContributionSink: Send + Sync {
    fn apply<'a>(
        &'a self,
        owner: &'a str,
        snapshot: ContributionSnapshot,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
}

/// Lightweight notification pushed by an extension over Host Bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostBridgeNotification {
    pub owner: String,
    pub level: NotifyLevel,
    pub message: String,
}

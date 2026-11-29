//! What a guest may call of the Agent itself, beside the workspace it reads
//! and the settings it was given.
//!
//! The methods are the host's own: this crate knows only their names and
//! their JSON shapes, so the services they reach (the kernel's sessions, its
//! memory) stay on the other side of [`AgentActionsPort`], which the facade
//! implements. A method that changes something is not here: it belongs to a
//! tool, which carries the approval and the call it runs in.

use serde_json::Value;

/// The Agent's own methods, as a guest calls them.
pub trait AgentActionsPort: Send + Sync {
    /// Answers `method` with `args`, for the guest of the package `id`.
    /// Everything a guest may not do is this call's error.
    fn call(&self, id: &str, method: &str, args: Value) -> Result<Value, String>;
}

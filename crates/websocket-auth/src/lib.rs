//! The credential a WebSocket client presents before its upgrade is served.
//!
//! Two modes, and the caller says which: a capability token, compared by the
//! SHA-256 digest of what the client sent, and a signed bearer token, a JWT
//! signed with a shared secret. A policy is loaded once — changing a secret
//! file does not change a policy already loaded — so what a long-running
//! server checks is what it started with.
//!
//! The credential is read from `Authorization: Bearer`. Nothing reads a
//! query parameter: a URL ends up in logs and proxy records, and a secret
//! belongs nowhere near them.
//!
//! An unauthenticated listener is only refused at a non-loopback address,
//! which is the caller's decision ([`is_unauthenticated_non_loopback_listener`]);
//! this crate only says whether a policy is empty.

mod cli;
mod policy;

pub use cli::{WebsocketAuthArgs, WebsocketAuthCliMode};
pub use policy::{
    authorize_upgrade, identify_capability, identify_upgrade,
    is_unauthenticated_non_loopback_listener, parse_token_sha256, policy_from_settings,
    WebsocketAuthConfig, WebsocketAuthError, WebsocketAuthPolicy, WebsocketAuthSettings,
    WebsocketCapabilityTokenSource, DEFAULT_CLOCK_SKEW_SECONDS, MINIMUM_SECRET_BYTES,
};

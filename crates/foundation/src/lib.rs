//! The Agent's copy of `hanafubuki-foundation`: the domain-neutral
//! primitives its crates share, trimmed to what they use. A fix to a module
//! with a twin in the application's foundation is ported by hand.
//!
//! This crate deliberately contains no Tauri types, domain phase enums,
//! registries, filesystem repositories, or application orchestration.

pub mod agent_settings;
pub mod background_worker;
pub mod blocking;
pub mod cancellation;
pub mod diagnostic;
pub mod environment;
pub mod environment_policy;
pub mod file_links;
pub mod file_lock;
pub mod file_match;
pub mod json_millis;
pub mod json_normalization;
pub mod memory_version;
pub mod module_faults;
#[cfg(feature = "oauth-callback")]
pub mod oauth_callback;
pub mod panic;
pub mod patch_display;
pub mod paths;
pub mod persistence;
pub mod proxy;
pub mod secrets;
pub mod settings;
pub mod startup_timings;
pub mod terminal_text;
pub mod trace_content;
pub mod url_policy;
pub mod user_agent;

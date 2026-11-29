//! The Agent's panic-hook bridge for embedding hosts and the standalone binary.

use hanafubuki_agent_foundation::panic as foundation;

pub use hanafubuki_agent_foundation::panic::{
    catch_panic, catch_panic_async, configure_crash_record, recorded_panics, PanicFaultSummary,
};

/// Whether the Agent or Kardia catches a panic at this point on the current
/// thread. An embedding host can ask this before creating an Agent instance.
pub fn is_panic_contained() -> bool {
    foundation::is_panic_contained() || kardia_contains_panic()
}

/// Installs the standalone hook with the same containment rules an embedding
/// host sees through [`is_panic_contained`].
pub fn install_panic_hook(logging_blocked: fn() -> bool) {
    foundation::install_panic_hook_with(logging_blocked, kardia_contains_panic);
}

fn kardia_contains_panic() -> bool {
    kardia_core::is_listener_panic_contained()
        || hanafubuki_agent_plugin_packages::is_guest_panic_contained()
}

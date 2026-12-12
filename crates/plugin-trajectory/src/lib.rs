//! Kardia capability for inspecting a session without activating it.
mod service;
pub use service::{
    trajectory_plugin, Fact, Facts, TrajectoryReadPort, TrajectoryService, TRAJECTORY_PLUGIN,
};

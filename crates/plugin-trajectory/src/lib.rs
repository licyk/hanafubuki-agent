//! Kardia capability for inspecting a session without activating it.
mod changes;
mod service;
pub use service::{
    trajectory_plugin, Fact, Facts, TrajectoryReadPort, TrajectoryService,
    DEFAULT_RECORD_MEASUREMENTS, TRAJECTORY_PLUGIN,
};

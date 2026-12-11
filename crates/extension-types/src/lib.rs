//! Owned data exchanged between human-facing extensions and their clients.
mod actions;
mod groups;
pub use actions::{
    ActionArgument, ActionCatalog, ActionDescriptor, ActionId, ActionInput, ActionPlacement,
    ExtensionReport, ReportPage, ReportRow, StatusField,
};
pub use groups::ToolGroupHint;

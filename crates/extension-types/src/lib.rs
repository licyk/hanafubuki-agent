//! Owned data exchanged between human-facing extensions and their clients.
mod actions;
pub use actions::{
    ActionArgument, ActionCatalog, ActionDescriptor, ActionId, ActionInput, ActionPlacement,
    ExtensionReport, ReportPage, ReportRow,
};

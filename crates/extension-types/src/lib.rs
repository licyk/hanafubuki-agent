//! Owned data exchanged between human-facing extensions and their clients.
mod actions;
mod contributions;
mod display;
mod groups;
mod status;

pub use actions::{
    ActionArgument, ActionCatalog, ActionContinuation, ActionDescriptor, ActionId, ActionInput,
    ActionOutcome, ActionPlacement, ExtensionReport, FormField, FormFieldKind, NotifyLevel,
    ReportPage, ReportRow, SelectOption, StatusField,
};
pub use contributions::{
    ContributionSnapshot, DynamicActionSpec, DynamicContextSectionSpec, DynamicHooksSpec,
    DynamicPromptSpec, DynamicToolEffect, DynamicToolExecution, DynamicToolRisk, DynamicToolSpec,
};
pub use display::{BadgeItem, ToolDisplayHint, ViewBlock, ViewPage};
pub use groups::ToolGroupHint;
pub use status::{StatusTone, StatusWidget, StatusWidgetCatalog};

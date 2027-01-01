//! Scoped contributions for a single terminal client.
mod command;
mod host;

pub use command::{
    ui_plugin, Command, CommandHandle, CommandRegistry, Intent, Selection, UiContext, BUILTIN_OWNER,
};
pub use hanafubuki_agent_extension_types::{
    ActionId, ActionOutcome, ExtensionReport, NotifyLevel, ReportPage, ReportRow, StatusTone,
    StatusWidget, StatusWidgetCatalog, ViewBlock, ViewPage,
};
pub use host::UiHost;
pub use kardia_core::PluginDef;

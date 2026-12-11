//! Scoped contributions for a single terminal client.
mod command;
mod host;

pub use command::{
    ui_plugin, Command, CommandHandle, CommandRegistry, Intent, Selection, UiContext, BUILTIN_OWNER,
};
pub use hanafubuki_agent_extension_types::{ActionId, ExtensionReport, ReportPage, ReportRow};
pub use host::UiHost;
pub use kardia_core::PluginDef;

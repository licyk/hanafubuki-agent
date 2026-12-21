//! Settings, preferences and model policy shared by configuration owners and clients.
mod catalog;
pub use catalog::{
    SettingChange, SettingSource, SettingState, SettingWriteOp, SettingsGroup, SettingsSection,
    SettingsWrite, SettingsWriteOutcome,
};
mod terminal;
pub use terminal::{
    AgentAgentsGrouping, AgentAlternateScreen, AgentCopyOnSelect, AgentMouseScrollSpeed,
    AgentResumeCwd, AgentRightClickPaste, AgentScrollbackMouse, AgentStatusLineOverflow,
    AgentStatusLinePlace, AgentTuiPreferences, AgentTuiPreferencesPatch, AgentTuiPreset,
    AgentTuiRendering, AgentWelcomeTheme, MAX_PRESET_INPUT_BYTES, STATUS_LINE_ROWS,
    STATUS_LINE_SCOPES,
};
mod model;
pub use model::{
    AgentContributionSource, AgentImageInputPolicy, AgentInputCapabilitiesSettings,
    AgentModelImageInput, AgentModelOverrideSettings, AgentModelPolicySettings, AgentModelProtocol,
    AgentModelToolEncoding, AgentProviderHeaderSettings, AgentProviderRegistrySettings,
    AgentProviderSettings, AgentRemoteCompactionCapability, AgentTurnBudgetSettings,
    DEFAULT_AGENT_AUTO_COMPACT_THRESHOLD_PERCENT,
};

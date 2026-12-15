//! Typed application views and requests shared by Agent hosts and clients.
mod advisor;
pub use advisor::{
    Adoption, AdvisorAnswer, AdvisorSessionStatus, AdvisorStats, AdvisorTrigger, Validation,
};
mod tasks;
pub use tasks::{
    AgentBackgroundEvent, AgentBackgroundStatus, AgentBackgroundTasks, AgentBackgroundTerminal,
    AgentSubagentState, AgentSubagentStatus, AgentTaskAction, AgentTaskDetails, AgentTaskView,
    AgentTerminalTarget, AgentWakePause, AgentWakeState,
};
mod sessions;
pub use sessions::{
    AgentEditFromTurn, AgentGoalBudgets, AgentLiveSession, AgentProjectGroup, AgentProjectPage,
    AgentRecap, AgentSessionStatusView, AgentWaiting, AgentWorktree, MAXIMUM_IMAGE_PIXELS,
    MAXIMUM_SOURCE_IMAGES_BYTES, MAXIMUM_SOURCE_IMAGE_BYTES,
};
mod transcript;
pub use transcript::{
    AgentBackgroundUpdate, AgentFileReference, AgentFileReferencePage, AgentItemFileReferences,
    AgentPresentedPage, AgentTranscriptEntry, AgentTranscriptReview,
};
mod hooks;
pub use hooks::{AgentHook, AgentHookHandler, AgentHooks};
mod interface;
pub use interface::{record_selection, AgentInterfacePatch, AgentInterfaceState, AgentsMarks};
mod models;
pub use models::{AgentListedModel, AgentProviderModelCatalogResult};
mod plugins;
pub use plugins::{
    AgentMarketplace, AgentMarketplacePlugin, AgentPackageContent, AgentPackageGuest,
    AgentPackageStatus, AgentPluginContextContribution, AgentPluginContributions, AgentPluginGroup,
    AgentPluginOptionsStatus, AgentPluginOverview, AgentPluginStatus,
};
mod review;
pub use review::{
    findings_block, AgentReviewCodeLocation, AgentReviewCommit, AgentReviewFinding,
    AgentReviewLineRange, AgentReviewOutput, AgentReviewTarget, AgentReviewTargets,
};
mod mcp;
pub use mcp::{
    McpApplicationSnapshot, McpOAuthCallbackRequest, McpOAuthCancelRequest, McpOAuthLoginRequest,
    McpPluginServerSnapshot, McpToolSnapshot,
};
mod settings;
pub use settings::{
    SettingsAction, SettingsActionOutcome, SettingsActionRequest, SettingsActionScope,
    SettingsCatalog, SettingsCollection, SettingsRecord, SettingsToolChoices,
};
pub mod image_file;
mod settings_fields;
pub use settings_fields::{
    package_setting_key, package_settings_prefix, quoted_setting_key, reasoning_effort_choices,
};
mod input;
pub use input::{AgentInputDraft, AgentInputReceipt, AgentInputState, DesktopAgentImageInput};

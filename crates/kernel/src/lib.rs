//! Tauri-free Agent domain boundary.
//!
//! The crate owns Agent session/turn state, committed conversation history,
//! model sampling, typed tool dispatch, cancellation, archive/restore and
//! confirmed permanent deletion.
//! It deliberately knows nothing about application services or Tauri.

pub mod activity;
mod admission;
mod approved_action;
mod bounded_call;
pub mod budget;
mod context;
pub mod conversation;
mod core_tools;
mod kernel_faults;
pub mod limits;
pub mod loop_control;
mod memory;
pub mod model;
mod model_metadata;
pub mod parallel_tool_runtime;
/// billion-context's panel helpers (`hanafubuki-agent-compression`), with
/// which an interface draws a request's groups and its prompt cache as
/// `/compression`'s panel does.
pub mod panel {
    pub use hanafubuki_agent_compression::{
        bar, cache_hit_stats, format_compact_tokens, format_hit_rate, CacheHitSummary,
        CacheUsageSample,
    };
}
pub mod permission;
pub mod plugin;
pub mod service;
pub mod tool_catalog;
mod tool_output;
pub mod tool_runtime;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use admission::collect_turn_extensions;
pub use budget::{
    AgentBudgetError, AgentTurnBudgetLedger, AgentTurnBudgetPolicy,
    ABSOLUTE_MAX_IDLE_TIMEOUT_SECONDS, ABSOLUTE_MAX_IN_FLIGHT_TOOLS,
    ABSOLUTE_MAX_PENDING_INPUT_ITEMS,
};
pub use context::collect_world_state;
pub use conversation::{
    AgentCompactionCheckpoint, AgentConversationCommit, AgentConversationDelta,
    AgentHistoryAppendAck, AgentHistoryBase, AgentHistoryFollowUp, AgentHistoryForkPoint,
    AgentHistoryItem, AgentHistoryItemId, AgentHistoryMutation, AgentHistoryRecord,
    AgentHistoryRecordPayload, AgentHistorySortDirection, AgentHistoryStore,
    AgentHistoryStoreError, AgentImageAttachmentLoad, AgentImageAttachmentLoadAck,
    AgentInterruptedExecution, AgentModelContextBoundary, AgentQuarantinedSession,
    AgentRecentInput, AgentRecoveredSession, AgentRecoveryLoadFailure, AgentRecoveryReport,
    AgentSessionListRequest, AgentSessionOpenResult, AgentSessionPage, AgentSessionParentFilter,
    AgentTranscriptPage, AgentTranscriptPageRequest, AgentTurnPageRequest, AgentTurnRecovery,
    EphemeralAgentHistoryStore, PersistedAgentRuntimeState, PersistedAgentTurn,
    AGENT_HISTORY_FORMAT_VERSION, AGENT_SESSION_PAGE_SIZE_MAX, AGENT_TRANSCRIPT_PAGE_SIZE_MAX,
    RECENT_USER_MESSAGES_MAX,
};
pub use core_tools::AgentCoreTool;
pub use hanafubuki_agent_approval::{
    AgentPermissionMode, ApprovalAction, ApprovalActionDigest, ApprovalActionKind,
    ApprovalDecision, ApprovalDecisionSource, ApprovalOrigin, ApprovalRequest, ApprovalRequestId,
    ApprovalResolution, ApprovalRiskClass, ApprovalUserDecision, AuthorizedAction,
    PermissionRequirement, SandboxEscalation,
};
pub use hanafubuki_agent_model_api::{
    fetch_models_dev, flattened_tool_call_name, json_object_text, request_json_object,
    request_reasoning_effort, KnownReasoning, ModelApiProtocol, ModelCatalogEntry,
    ModelCompactionCapability, ModelCredential, ModelEndpointLease, ModelError, ModelEvent,
    ModelHeader, ModelHttpProxy, ModelImageDetail, ModelImageInputCapability,
    ModelImageInputPolicy, ModelInputCapabilities, ModelInputCapabilityPolicy, ModelInputItem,
    ModelJsonObjectAnswer, ModelJsonObjectError, ModelJsonObjectRequest, ModelJsonObjectTool,
    ModelJsonSchemaOutput, ModelMetadata, ModelMetadataSource, ModelOutputFormat, ModelOutputItem,
    ModelReasoningConfig, ModelReasoningEffort, ModelReasoningReplay, ModelReasoningSupport,
    ModelRequest, ModelRetryPolicy, ModelSession, ModelStructuredOutputCapability, ModelToolChoice,
    ModelToolEncoding, ModelToolSpec, ModelUsage, ModelUserContent, ModelsDevCatalog, Sourced,
    MODELS_DEV_URL,
};
pub use hanafubuki_agent_session_types::trajectory;
pub use hanafubuki_agent_skills::{SkillId, SkillScope};
pub use hanafubuki_agent_tool_contracts::{
    ToolCatalogRevision as AgentToolCatalogRevision, ToolExecutionClass as AgentToolExecutionClass,
    ToolExposure, ToolGeneration as AgentToolGeneration, ToolId as AgentToolId, ToolOutputContent,
    ToolProviderCapabilities, ToolProviderId as AgentToolProviderId, ToolSpec,
};
pub use kernel_faults::{AgentKernelFaultSink, NoopAgentKernelFaultSink};
pub use limits::{AgentHardLimits, FIRST_BATCH_HARD_LIMITS};
pub use loop_control::{
    sampling_progress_digest, AgentFollowUpReason, AgentNoProgressError, AgentNoProgressState,
    AgentProgressDigest, SamplingRequestResult,
};
pub use model::{
    compress_call_ranges, AgentActivityAction, AgentActivityId, AgentActivityKind,
    AgentActivityOutputPreview, AgentActivityPhase, AgentActivityPresentation,
    AgentActivitySnapshot, AgentAsyncQuestion, AgentAsyncQuestionReply, AgentAttachmentId,
    AgentBackgroundCompactionState, AgentBackgroundCompactionThreshold, AgentBackgroundWork,
    AgentChildSessionBase, AgentChildSessionRequest, AgentCompactionGeneration, AgentCompactionId,
    AgentCompactionImplementation, AgentCompactionOutcome, AgentCompactionPhase,
    AgentCompactionReason, AgentCompactionSnapshot, AgentCompactionStatus, AgentCompactionStrategy,
    AgentCompactionTrigger, AgentCompactionUsage, AgentCompressRange, AgentCompressionChain,
    AgentCompressionDelta, AgentCompressionState, AgentCompressionStats, AgentCompressionStatus,
    AgentCompressionSummary, AgentCompressionUpdate, AgentConfiguredModelFacts, AgentContentStore,
    AgentContentStoreStats, AgentContextComposition, AgentContextRequest, AgentContextSection,
    AgentContextTokenStatus, AgentContextTools, AgentContextWindowId, AgentContextWindowSnapshot,
    AgentContinuationHookGeneration, AgentContinuationHookId, AgentContinuationHookOutcome,
    AgentContinuationHookProviderId, AgentError, AgentEvent, AgentEventBatch, AgentEventKind,
    AgentEventSequence, AgentEventSink, AgentExecutionActivityRef, AgentExecutionProgressStatus,
    AgentGeneration, AgentGoal, AgentGoalChange, AgentGoalOrigin, AgentGoalStatus,
    AgentHierarchicalCompression, AgentHookEvent, AgentHookOutcome, AgentHostContext,
    AgentImageAttachmentRef, AgentImageDetail, AgentLocalTime, AgentMemoryCitationSnapshot,
    AgentMemoryContributionMode, AgentMemoryContributionState, AgentMessageId, AgentMessagePhase,
    AgentModelRetryStage, AgentModelSessionGeneration, AgentModelUsage, AgentPlanBlock,
    AgentPlanImplementationRequest, AgentReasoningCheckpoint, AgentReasoningId,
    AgentReasoningPhase, AgentReasoningSnapshot, AgentReportedPrompt, AgentRevision,
    AgentSamplingRetryPolicy, AgentSelectedModel, AgentSentRequest, AgentSessionConfig,
    AgentSessionContext, AgentSessionForkOutcome, AgentSessionForkRequest,
    AgentSessionHeadForkOutcome, AgentSessionHeadForkRequest, AgentSessionId,
    AgentSessionLifecycle, AgentSessionMode, AgentSessionModelConfigurationUpdate,
    AgentSessionOrigin, AgentSessionPersistence, AgentSessionRuntimeSnapshot, AgentSessionSummary,
    AgentSessionTitle, AgentSessionTitleRenameRequest, AgentSessionTitleSource,
    AgentSessionWorkspace, AgentShutdownDiagnostic, AgentSkillRef, AgentSteeringAccepted,
    AgentSteeringInput, AgentSteeringSequence, AgentSteeringSubmission, AgentTaskPlanSnapshot,
    AgentTaskPlanStep, AgentTaskPlanStepStatus, AgentToolOutputTruncation, AgentToolPresentation,
    AgentToolProgressUpdate, AgentTurnAccepted, AgentTurnCancellationOutcome, AgentTurnId,
    AgentTurnInput, AgentTurnOrigin, AgentTurnOutcome, AgentTurnPhase, AgentTurnSnapshot,
    AgentTurnTerminalReason, AgentUsageSource, AgentUserInputAccepted, AgentUserInputAnswer,
    AgentUserInputOption, AgentUserInputQuestion, AgentUserInputRequest, AgentUserInputRequestId,
    AgentUserInputResolution, AgentUserInputResponse, AgentUserShellCommand,
    AgentWorldStateSection, AgentWorldStateSnapshot, AgentWorldStateUpdate,
    ConfirmedAgentSessionDeletion, ContextSectionKind, ConversationItem, PermissionAssessment,
    PermissionAssessmentOutcome, PermissionReviewStatus, PermissionRiskLevel,
    PermissionUserAuthorization, PreparedAgentImage, PreparedAgentSessionDeletion,
    AGENT_SESSION_TITLE_MAX_CHARS, MAXIMUM_AGENT_PLUGIN_WORLD_STATE_SECTIONS,
    MAXIMUM_AGENT_WORLD_STATE_SECTIONS, MAXIMUM_AGENT_WORLD_STATE_SECTION_BYTES,
    MAXIMUM_AGENT_WORLD_STATE_TOTAL_BYTES, MAXIMUM_HOST_CONTEXT_BYTES,
    MAXIMUM_USER_IMAGES_PER_MESSAGE,
};
pub use model::{
    stricter_permission_mode, AgentCapabilityScope, AgentCapabilityScopeSummary, AgentToolScope,
    ToolIdentity, ToolPattern, CORE_PLUGINS, MAX_SCOPE_TOOL_PATTERNS, MAX_TOOL_PATTERN_BYTES,
};
pub use model::{
    wake_events_record, AgentClosedBackgroundTerminal, AgentSubagentWake, AgentTerminalWake,
    AgentThreadOrigin, AgentThreadReceipt, AgentWakeEvent, AgentWakeFilter, AgentWakePolicy,
    AgentWakeQueue, AgentWakeQueued, AgentWakeSource, AgentWakeTurnAccepted,
    MAXIMUM_QUEUED_WAKE_MESSAGES, MAXIMUM_WAKE_ANSWER_BYTES, MAXIMUM_WAKE_COMMAND_BYTES,
    MAXIMUM_WAKE_OUTPUT_BYTES,
};
pub use model_metadata::{ModelMetadataSnapshot, ModelMetadataStore};
pub use parallel_tool_runtime::{
    AgentToolExecutionGate, AgentToolExecutionGateError, AgentToolExecutionPermit, CompletionSet,
    ToolCallRuntime,
};
pub use permission::{
    build_permission_review_evidence, review_permission, PermissionReviewError,
    PermissionReviewEvidence, PermissionReviewEvidenceEntry, PermissionReviewEvidenceRole,
    PermissionReviewOmission, PERMISSION_REVIEW_TIMEOUT,
};
pub use plugin::{kernel_plugin, AgentKernelRegistries};
pub use service::{user_shell_display, AgentService, AgentToolCallDisplay, ModelAddress};
pub use service::{AgentThreadObservation, AgentThreadOperation};
pub use tool_catalog::{
    validate_dynamic_tool_arguments, AgentMemoryContextEffect, AgentPlannedTool,
    AgentPlannedToolBinding, AgentToolCatalogContext, AgentToolCatalogError,
    AgentToolHandlerBinding, AgentToolPlan, AgentToolSearchIndexCache, AgentToolSearchInfo,
    AgentToolSearchMatch, AgentToolSelection, AgentToolTrust, DEFAULT_AGENT_TOOL_SEARCH_RESULTS,
    MAX_AGENT_DIRECT_TOOL_ENTRIES, MAX_AGENT_DIRECT_TOOL_SCHEMA_BYTES,
    MAX_AGENT_TOOL_CATALOG_ENTRIES, MAX_AGENT_TOOL_CATALOG_SCHEMA_BYTES,
    MAX_AGENT_TOOL_SEARCH_RESULTS,
};
pub use tool_runtime::{
    ActivatedSkillContext, AgentToolError, AgentToolInvocationContext, AgentToolOutput,
    AgentToolProgressSink, NoopAgentToolProgressSink,
};

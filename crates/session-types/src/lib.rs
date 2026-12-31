//! Session contracts shared by the runtime and its clients.
pub mod budget;
mod composer_prediction;
pub use composer_prediction::{AgentComposerPrediction, AgentComposerPredictionRequest};
pub mod conversation;
pub mod model;
mod progress;
mod selection;
pub mod trajectory;
pub use budget::{
    AgentBudgetError, AgentTurnBudgetLedger, AgentTurnBudgetPolicy,
    ABSOLUTE_MAX_IDLE_TIMEOUT_SECONDS, ABSOLUTE_MAX_PENDING_INPUT_ITEMS,
};
pub use conversation::{
    AgentCompactionCheckpoint, AgentConversationCommit, AgentConversationDelta, AgentHistoryBase,
    AgentHistoryForkPoint, AgentHistoryItem, AgentHistoryItemId, AgentHistoryMutation,
    AgentHistoryRecord, AgentHistoryRecordPayload, AgentHistorySortDirection,
    AgentHistoryStoreError, AgentInterruptedExecution, AgentModelContextBoundary,
    AgentQuarantinedSession, AgentRecentInput, AgentRecoveredSession, AgentRecoveryLoadFailure,
    AgentRecoveryReport, AgentSessionListRequest, AgentSessionOpenResult, AgentSessionPage,
    AgentSessionParentFilter, AgentTranscriptPage, AgentTranscriptPageRequest,
    AgentTurnPageRequest, AgentTurnRecovery, AgentTurnTiming, PersistedAgentRuntimeState,
    PersistedAgentTurn, AGENT_HISTORY_FORMAT_VERSION, AGENT_SESSION_PAGE_SIZE_MAX,
    AGENT_TRANSCRIPT_PAGE_SIZE_MAX, RECENT_USER_MESSAGES_MAX,
};
pub use hanafubuki_agent_tool_contracts::{
    ToolCatalogRevision as AgentToolCatalogRevision, ToolExecutionClass as AgentToolExecutionClass,
    ToolExposure, ToolGeneration as AgentToolGeneration, ToolId as AgentToolId, ToolOutputContent,
    ToolProviderCapabilities, ToolProviderId as AgentToolProviderId, ToolSpec,
};
pub use model::{
    compress_call_ranges, stricter_permission_mode, wake_events_record, AgentActivityAction,
    AgentActivityId, AgentActivityKind, AgentActivityOutputPreview, AgentActivityPhase,
    AgentActivityPresentation, AgentActivitySnapshot, AgentAsyncQuestion, AgentAsyncQuestionReply,
    AgentAttachmentId, AgentBackgroundCompactionState, AgentBackgroundCompactionThreshold,
    AgentBackgroundUpdate, AgentBackgroundWork, AgentCapabilityScope, AgentCapabilityScopeSummary,
    AgentChildSessionBase, AgentChildSessionRequest, AgentClosedBackgroundTerminal,
    AgentCompactionGeneration, AgentCompactionId, AgentCompactionImplementation,
    AgentCompactionOutcome, AgentCompactionPhase, AgentCompactionReason, AgentCompactionSnapshot,
    AgentCompactionStatus, AgentCompactionStrategy, AgentCompactionTrigger, AgentCompactionUsage,
    AgentCompressRange, AgentCompressionChain, AgentCompressionDelta, AgentCompressionState,
    AgentCompressionStats, AgentCompressionStatus, AgentCompressionSummary, AgentCompressionUpdate,
    AgentConfiguredModelFacts, AgentContentStore, AgentContentStoreStats, AgentContextComposition,
    AgentContextRequest, AgentContextSection, AgentContextTokenStatus, AgentContextTools,
    AgentContextWindowId, AgentContextWindowSnapshot, AgentContinuationHookGeneration,
    AgentContinuationHookId, AgentContinuationHookOutcome, AgentContinuationHookProviderId,
    AgentError, AgentEvent, AgentEventBatch, AgentEventKind, AgentEventSequence, AgentEventSink,
    AgentExecutionActivityRef, AgentExecutionProgressStatus, AgentGeneration, AgentGoal,
    AgentGoalChange, AgentGoalOrigin, AgentGoalStatus, AgentHierarchicalCompression,
    AgentHookEvent, AgentHookOutcome, AgentHostContext, AgentImageAttachmentRef, AgentImageDetail,
    AgentLocalTime, AgentMemoryCitationSnapshot, AgentMemoryContributionMode,
    AgentMemoryContributionState, AgentMessageId, AgentMessagePhase, AgentModelRetryStage,
    AgentModelSessionGeneration, AgentModelUsage, AgentPlanBlock, AgentPlanImplementationRequest,
    AgentReasoningCheckpoint, AgentReasoningId, AgentReasoningPhase, AgentReasoningSnapshot,
    AgentReportedPrompt, AgentRevision, AgentSamplingRetryPolicy, AgentSelectedModel,
    AgentSentRequest, AgentSessionConfig, AgentSessionContext, AgentSessionForkOutcome,
    AgentSessionForkRequest, AgentSessionHeadForkOutcome, AgentSessionHeadForkRequest,
    AgentSessionId, AgentSessionLifecycle, AgentSessionMode, AgentSessionModelConfigurationUpdate,
    AgentSessionOrigin, AgentSessionPersistence, AgentSessionRuntimeSnapshot, AgentSessionSummary,
    AgentSessionTitle, AgentSessionTitleRenameRequest, AgentSessionTitleSource,
    AgentSessionWorkspace, AgentShutdownDiagnostic, AgentSkillRef, AgentSteeringAccepted,
    AgentSteeringInput, AgentSteeringSequence, AgentSteeringSubmission, AgentSubagentWake,
    AgentTaskPlanSnapshot, AgentTaskPlanStep, AgentTaskPlanStepStatus, AgentTerminalWake,
    AgentThreadOrigin, AgentThreadReceipt, AgentToolOutputTruncation, AgentToolPresentation,
    AgentToolProgressUpdate, AgentToolScope, AgentTurnAccepted, AgentTurnCancellationOutcome,
    AgentTurnId, AgentTurnInput, AgentTurnOrigin, AgentTurnOutcome, AgentTurnPhase,
    AgentTurnSnapshot, AgentTurnTerminalReason, AgentUsageSource, AgentUserInputAccepted,
    AgentUserInputAnswer, AgentUserInputOption, AgentUserInputQuestion, AgentUserInputRequest,
    AgentUserInputRequestId, AgentUserInputResolution, AgentUserInputResponse,
    AgentUserShellCommand, AgentWakeEvent, AgentWakeFilter, AgentWakePolicy, AgentWakeQueue,
    AgentWakeQueued, AgentWakeSource, AgentWakeTurnAccepted, AgentWorldStateSection,
    AgentWorldStateSnapshot, AgentWorldStateUpdate, ConfirmedAgentSessionDeletion,
    ContextSectionKind, ConversationItem, PermissionAssessment, PermissionAssessmentOutcome,
    PermissionReviewStatus, PermissionRiskLevel, PermissionUserAuthorization, PreparedAgentImage,
    ToolIdentity, ToolPattern, AGENT_SESSION_TITLE_MAX_CHARS, CORE_PLUGINS,
    MAXIMUM_AGENT_PLUGIN_WORLD_STATE_SECTIONS, MAXIMUM_AGENT_WORLD_STATE_SECTIONS,
    MAXIMUM_AGENT_WORLD_STATE_SECTION_BYTES, MAXIMUM_AGENT_WORLD_STATE_TOTAL_BYTES,
    MAXIMUM_HOST_CONTEXT_BYTES, MAXIMUM_QUEUED_WAKE_MESSAGES, MAXIMUM_USER_IMAGES_PER_MESSAGE,
    MAXIMUM_WAKE_ANSWER_BYTES, MAXIMUM_WAKE_COMMAND_BYTES, MAXIMUM_WAKE_OUTPUT_BYTES,
    MAX_SCOPE_TOOL_PATTERNS, MAX_TOOL_PATTERN_BYTES,
};
pub use progress::{AgentNoProgressError, AgentNoProgressState, AgentProgressDigest};
pub use selection::AgentToolSelection;
mod tool_display;
pub use tool_display::AgentToolCallDisplay;

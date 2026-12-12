//! Durable history store and its asynchronous acknowledgements.
use crate::{AgentRevision, AgentSessionId, AgentTurnId, ConversationItem};

pub use hanafubuki_agent_session_types::conversation::{
    AgentCompactionCheckpoint, AgentConversationCommit, AgentConversationDelta, AgentHistoryBase,
    AgentHistoryForkPoint, AgentHistoryItem, AgentHistoryItemId, AgentHistoryMutation,
    AgentHistoryRecord, AgentHistoryRecordPayload, AgentHistorySortDirection,
    AgentHistoryStoreError, AgentInterruptedExecution, AgentModelContextBoundary,
    AgentQuarantinedSession, AgentRecentInput, AgentRecoveredSession, AgentRecoveryLoadFailure,
    AgentRecoveryReport, AgentSessionListRequest, AgentSessionOpenResult, AgentSessionPage,
    AgentSessionParentFilter, AgentTranscriptPage, AgentTranscriptPageRequest,
    AgentTurnPageRequest, AgentTurnRecovery, PersistedAgentRuntimeState, PersistedAgentTurn,
    AGENT_HISTORY_FORMAT_VERSION, AGENT_SESSION_PAGE_SIZE_MAX, AGENT_TRANSCRIPT_PAGE_SIZE_MAX,
    RECENT_USER_MESSAGES_MAX,
};
mod acknowledgement;
mod ephemeral;
mod store;

pub use acknowledgement::{
    AgentHistoryAppendAck, AgentHistoryFollowUp, AgentImageAttachmentLoad,
    AgentImageAttachmentLoadAck,
};
pub use ephemeral::EphemeralAgentHistoryStore;
pub use store::AgentHistoryStore;

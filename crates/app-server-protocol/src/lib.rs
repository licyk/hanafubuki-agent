//! The protocol an application speaks to drive this Agent, and that the
//! `remote` row speaks to drive another one.
//!
//! One crate holds the method names and the payloads so that the server and
//! the client cannot disagree: both depend on it, so renaming a method or a
//! field breaks both at compile time rather than at a connection.
//!
//! The framing is JSON-RPC 2.0, one object to a line: a request carries an
//! id, a notification does not, a response answers a request's id, and the
//! error codes are JSON-RPC's own where they apply ([`error`]).
//!
//! The payloads an event carries are this repository's own: [`frame`] wraps
//! them, and the event itself is the one `exec --json` writes, so the
//! terminal, a driven peer and a supervising client all read one shape.

pub mod error;
pub mod extensions;
pub mod filesystem;
pub mod frame;
pub mod images;
pub mod input;
pub mod maintenance;
pub mod method;
pub mod payload;
pub mod plan;
pub mod settings;
pub mod threads;

pub use error::RpcError;
pub use frame::{Frame, RequestId};
pub use method::{
    METHOD_ADVISOR_STATS, METHOD_ADVISOR_STATUS, METHOD_APPROVAL_ANSWER, METHOD_APPROVAL_REQUEST,
    METHOD_BACKGROUND_TASKS, METHOD_FS_LIST_DIRECTORIES, METHOD_GOAL_CLEAR, METHOD_GOAL_GET,
    METHOD_GOAL_PAUSE, METHOD_GOAL_RESUME, METHOD_GOAL_SET, METHOD_INITIALIZE,
    METHOD_INTERFACE_CHANGED, METHOD_MCP_SNAPSHOT, METHOD_MEMORY_CONTRIBUTION, METHOD_MEMORY_RESET,
    METHOD_MEMORY_SET_CONTRIBUTION, METHOD_MEMORY_STATUS, METHOD_PACKAGES_STATUS,
    METHOD_PERMISSIONS_APPROVE, METHOD_PLUGINS_STATUS, METHOD_PROVIDERS_REGISTRY,
    METHOD_QUESTION_ANSWER, METHOD_QUESTION_ASK, METHOD_ROLES_LIST, METHOD_SERVER_SHUTDOWN,
    METHOD_SESSION_ARCHIVE, METHOD_SESSION_CANCEL, METHOD_SESSION_CONTROL,
    METHOD_SESSION_CONTROL_CHANGED, METHOD_SESSION_CREATE, METHOD_SESSION_DELETE,
    METHOD_SESSION_EVENT, METHOD_SESSION_EVENTS, METHOD_SESSION_FORK, METHOD_SESSION_LIST,
    METHOD_SESSION_PERMISSION_MODES, METHOD_SESSION_PROMPT, METHOD_SESSION_RESTORE,
    METHOD_SESSION_RESUME, METHOD_SESSION_SET_MODEL, METHOD_SESSION_SET_PERMISSION_MODE,
    METHOD_SESSION_SET_SANDBOX_MODE, METHOD_SESSION_SNAPSHOT, METHOD_SESSION_STATUS,
    METHOD_SESSION_STEER, METHOD_SESSION_WORKING_DIRECTORY_GET,
    METHOD_SESSION_WORKING_DIRECTORY_SET, METHOD_SETTINGS_CHANGED, METHOD_SHUTDOWN,
    METHOD_SKILLS_LIST, NOTIFICATIONS, REQUESTS_FROM_SERVER,
};
pub use payload::{
    ApprovalAnswer, ApprovalDecision, ApprovalRequest as ApprovalRequestBody, ClientCapabilities,
    ClientInfo, ContentBlock, EditFromTurnParams, FsChangedNotification, FsEntry,
    FsListDirectoriesParams, FsListParams, FsListResult, FsReadParams, FsReadResult, FsRootsParams,
    FsRootsResult, FsUnwatchParams, FsWatchParams, FsWatchResult, GoalSetParams, InitializeParams,
    InitializeResult, PermissionsApproveParams, QuestionAnswer, QuestionAsked,
    RecentMessagesParams, RoleChoice, ServerInfo, SessionControlChangedParams, SessionControlMode,
    SessionControlParams, SessionControlResult, SessionControlState, SessionCreateParams,
    SessionCreateResult, SessionEventParams, SessionEventsParams, SessionForkParams,
    SessionForkResult, SessionIdParams, SessionListParams, SessionPermissionModesResult,
    SessionPromptParams, SessionPromptResult, SessionSetModelParams,
    SessionSetPermissionModeParams, SessionSetSandboxModeParams, SessionStatus,
    SessionStatusParams, SessionSteerParams, SessionSteerResult, SessionWorkingDirectorySetParams,
};

//! The payloads the methods carry, typed so that a field a side forgets does
//! not reach a peer as an unexplained absence.

use serde::{Deserialize, Serialize};

/// What a client asks for when it opens a connection.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeParams {
    /// The protocol version the client speaks ([`crate::error::PROTOCOL_VERSION`]).
    pub protocol_version: u32,
    /// What the client can be asked to do.
    #[serde(default)]
    pub capabilities: ClientCapabilities,
    /// Who the client is, for a server that logs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_info: Option<ClientInfo>,
}

/// A client's version, as its own answer names it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// What a client says it will answer. A server asks nothing the client did
/// not declare, and settles an approval the client cannot answer as a
/// refusal, so an omission narrows what the Agent does rather than widening
/// it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientCapabilities {
    /// It answers `approval/request`.
    #[serde(default)]
    pub approval_requests: bool,
    /// It answers `question/ask`.
    #[serde(default)]
    pub user_questions: bool,
}

/// The server's answer to `initialize`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<ServerInstance>,
    pub server_info: ServerInfo,
    /// The version both sides settled on.
    pub protocol_version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInstance {
    pub id: String,
    pub pid: u32,
    pub platform: String,
}

/// The server's own name and version.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
}

/// `session/create`: which kind of session, and which role narrows it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCreateParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

/// `session/create`'s answer: the session's id and what it was made as.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCreateResult {
    pub session_id: u64,
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

/// A payload that names one session.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionIdParams {
    pub session_id: u64,
}

/// `session/resume`: the session a reconnecting client takes over, and how
/// much of what it missed to send back with the answer.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionResumeParams {
    pub session_id: u64,
    /// The last sequence the client saw; omitted asks for everything kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_sequence: Option<u64>,
}

/// `session/resume`'s answer: the session as it is now, and the events the
/// client missed, so taking a session over and catching up is one call rather
/// than three.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionResumeResult {
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub oldest_available_sequence: u64,
    /// The session as the server has it.
    pub snapshot: serde_json::Value,
    /// What happened while the client was away.
    pub events: Vec<serde_json::Value>,
    /// The sequence the next event will carry.
    pub next_sequence: u64,
    /// Whether the session has a model to run its next turn with. A session
    /// recovered from the disk of a process that is gone takes its own
    /// Provider's, else the default one's; `false` when neither is there,
    /// which is the state the client reports as needing a model chosen.
    pub has_model: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionListParent {
    #[default]
    TopLevel,
    ChildrenOf(u64),
}

/// `session/list`: which sessions to read, and how many.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListParams {
    /// Include project and directory grouping information resolved by the server.
    #[serde(default)]
    pub include_projects: bool,
    /// Restrict the list to direct children of this session.
    #[serde(default)]
    pub parent: SessionListParent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_size: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// `available` or `archived`; `available` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// `list` in the direction the caller reads: `descending` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
}

/// `session/fork`: the session to copy, and where to cut it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionForkParams {
    pub session_id: u64,
    /// Cut before this turn; unset with `atHead` forks at the head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_turn_id: Option<String>,
    #[serde(default)]
    pub at_head: bool,
}

/// `session/fork`'s answer: the new session, and what it restored.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionForkResult {
    pub session_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_prompt: Option<String>,
}

/// A session mutation made against the version the caller observed.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionedSessionParams {
    pub session_id: u64,
    pub expected: SessionVersion,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionVersion {
    pub generation: u64,
    pub revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelsParams {
    pub provider_ids: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelForgetParams {
    pub provider_id: String,
    pub model: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetModelParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<SessionVersion>,
    pub session_id: u64,
    pub provider_id: String,
    pub model: String,
}

/// `session/set-mode`: `default` or `plan`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetModeParams {
    pub session_id: u64,
    pub mode: String,
}

/// `session/set-role`: the role the session takes, `default` for none.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetRoleParams {
    pub session_id: u64,
    pub role: String,
}

/// `session/set-effort`: the reasoning effort, `None` for the Provider's.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetEffortParams {
    pub session_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// `session/set-permission-mode`: who approves what the session's commands
/// do.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetPermissionModeParams {
    pub session_id: u64,
    pub mode: String,
}

/// `session/set-sandbox-mode`: what those commands can reach.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetSandboxModeParams {
    pub session_id: u64,
    pub mode: String,
}

/// `session/permission-modes`: what `/permissions` reports of a session — its
/// own mode, the configured one, the sandbox in effect and whether this
/// machine can give it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPermissionModesResult {
    /// The session's own permission mode; none for the configured one.
    pub permission: Option<String>,
    pub configured: String,
    /// The sandbox in effect: the session's own, else the Agent's
    /// configured one, else the platform's default.
    pub sandbox: String,
    /// The session's own sandbox mode, when it set one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_override: Option<String>,
    pub sandbox_available: bool,
    /// Why the sandbox is unavailable, when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_reason: Option<String>,
}

/// `permissions/approve`: the action automatic review denied, approved for
/// one retry.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionsApproveParams {
    pub session_id: u64,
    pub review_id: String,
}

/// `roles/list`'s answer: what `/role` offers, which is a role's name and
/// what it is for. A role's whole definition stays with the Agent that
/// applies it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleChoice {
    pub name: String,
    pub description: String,
}

/// `memory/set-contribution`: whether the session contributes to the memory
/// store, at the revision the panel read.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryContributionParams {
    pub session_id: u64,
    pub revision: u64,
    pub enabled: bool,
}

/// The session's contribution and the revision it now holds.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryContributionResult {
    pub mode: String,
    pub revision: u64,
}

/// `memory/reset`: the generation the panel read, so a store that changed
/// meanwhile is not wiped under a stale confirmation.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryResetParams {
    pub generation: u64,
}

/// `memory/reset`'s answer: the generation the store now holds.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryResetResult {
    pub generation: u64,
}

/// `skills/list`: every Skill, or the ones a session may use.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListSkillsParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<u64>,
}

/// `history/recent-messages`: the person's recent messages.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentMessagesParams {
    pub maximum: usize,
    /// Only the messages after this time, in milliseconds since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u128>,
}

/// `session/edit-from-turn`: the turn whose message is edited.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditFromTurnParams {
    pub session_id: u64,
    pub turn_id: String,
}

/// `fs/roots`: the roots the Agent's workspace has, or a session's own.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsRootsParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<u64>,
}

/// `fs/roots`'s answer: the roots, the primary one first.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsRootsResult {
    pub roots: Vec<String>,
}

/// `fs/read`: one document of the peer's workspace.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsReadParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<u64>,
    pub path: String,
    /// The bytes to carry at most; the server's own limit applies when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
}

/// `fs/read`'s answer: the path it resolved to and the bytes, base64 so that
/// a document that is not text crosses as it is.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsReadResult {
    pub path: String,
    pub bytes_base64: String,
}

/// `fs/list`: one directory of the peer's workspace.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsListParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<u64>,
    pub path: String,
}

/// `fs/list-directories`: the subdirectories of one directory, with no
/// workspace boundary — the question `/cd`'s picker asks.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsListDirectoriesParams {
    pub path: String,
}

/// One entry of a listed directory.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsEntry {
    pub name: String,
    pub path: String,
    pub directory: bool,
}

/// `fs/list`'s answer.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsListResult {
    pub entries: Vec<FsEntry>,
}

/// `worktree/create`: a worktree for the session, if one owns it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeCreateParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_session_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeRemoveParams {
    pub session_id: Option<u64>,
    pub path: String,
}

/// `worktree/bind`: the worktree the session continues in.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeBindParams {
    pub session_id: u64,
    pub path: String,
}

/// `goal/set`: the objective the session works toward, with its budgets.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalSetParams {
    pub session_id: u64,
    pub objective: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budgets: Option<serde_json::Value>,
}

/// `session/working-directory/set`: where the peer's turns run from now on.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkingDirectorySetParams {
    pub session_id: u64,
    pub path: String,
}

/// `session/events`: the session's history, from a sequence on. The history
/// is replayed on request rather than pushed, so a client that reconnects
/// asks for what it missed instead of receiving everything again.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventsParams {
    pub session_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_sequence: Option<u64>,
}

/// The content of a prompt, as the Agent takes it: text, or an image it was
/// given a path to.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ContentBlock {
    Image { image: crate::images::ImageInput },
    Text { text: String },
}

/// `session/prompt`: what to run, in which session.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptParams {
    pub session_id: u64,
    pub content_blocks: Vec<ContentBlock>,
    /// The client's time zone, so a turn's clock reads as the user's does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
}

/// `session/prompt`'s answer: a receipt, not the turn's outcome. The turn
/// runs on, and reports through `session.event`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptResult {
    pub turn_id: String,
    pub generation: u64,
}

/// `session/steer`: text put to the turn that is running.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSteerParams {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<crate::images::ImageInput>,
    pub session_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnIdentity>,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnIdentity {
    pub turn_id: String,
    pub generation: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionShellParams {
    pub session_id: u64,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnIdentity>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCancelParams {
    pub session_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnIdentity>,
}

/// `session/steer`'s answer: whether the running turn took it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSteerResult {
    pub accepted: bool,
    /// Where the message landed in the turn, and the session revision it
    /// leaves: the interface shows a steered message's position.
    #[serde(default)]
    pub sequence: u64,
    #[serde(default)]
    pub revision: u64,
}

/// What a client decides about an approval. `aborted` and a timeout are the
/// server's to produce, never the client's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    AllowOnce,
    AllowForSession,
    Deny,
}

/// `approval/request`: what the Agent needs settled, and by when.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub session_id: u64,
    pub turn_id: String,
    pub generation: u64,
    pub request_id: String,
    /// What is being approved, as the tool describes it.
    pub action: serde_json::Value,
    pub offers_allow_for_session: bool,
    pub expires_at_ms: u64,
}

/// `approval/answer`: the client's decision.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalAnswer {
    pub session_id: u64,
    pub turn_id: String,
    pub generation: u64,
    pub request_id: String,
    /// The client's decision. An approval is answered as its own call, so
    /// this is what the server settles the waiting request with.
    pub decision: ApprovalDecision,
}

/// `question/ask`: what the Agent asks a person.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionAsked {
    pub session_id: u64,
    pub turn_id: String,
    pub generation: u64,
    pub request_id: String,
    pub questions: serde_json::Value,
}

/// `question/answer`: the answers, or that the asking was cancelled.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionAnswer {
    pub session_id: u64,
    pub turn_id: String,
    pub generation: u64,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<serde_json::Value>,
    #[serde(default)]
    pub cancelled: bool,
}

/// `session/event`: one `AgentEvent`, the shape `exec --json` writes, and the
/// session it belongs to.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventParams {
    pub session_id: u64,
    pub event: serde_json::Value,
}

/// `session/status`: whether a session is working.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatusParams {
    pub session_id: u64,
    pub status: SessionStatus,
}

/// Whether a session has a turn running.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Idle,
    Running,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundControlParams<T> {
    pub session_id: u64,
    pub action: T,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionExportFileParams {
    pub session_id: u64,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SideCreateParams {
    pub session_id: u64,
    pub saved: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SideCloseParams {
    pub session_id: u64,
    pub archive: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SidePromptParams {
    pub session_id: u64,
    pub side_id: u64,
}

/// `review/start`: the session the review reports into, and what it reviews.
/// The target is the Agent's own type, carried as it writes itself so a new
/// kind of target needs no protocol change.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewStartParams {
    pub session_id: u64,
    pub target: serde_json::Value,
}

/// The completed review, or an expected terminal state of the review service.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "status", content = "value", rename_all = "camelCase")]
pub enum ReviewOutcome<T> {
    Finished(T),
    Cancelled,
    Unavailable(String),
}

/// `packages/grant-permissions`: what a plugin was granted. The permissions
/// are carried as the manifest's own type writes them.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageGrantParams {
    pub id: String,
    pub permissions: serde_json::Value,
}

/// `packages/set-settings`: a plugin's settings object, or `null` for none.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageSettingsParams {
    pub id: String,
    pub settings: serde_json::Value,
}

/// `model/metadata`: what is known of one model, named either by its
/// Provider and id (a model a session is switching to) or by the session that
/// runs it (the facts its own model was learned with). Exactly one of the two
/// forms is used.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMetadataParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<u64>,
}

/// `fs/watch`: a document to follow. The id is the client's, so the
/// notifications it gets name the watch it asked for.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsWatchParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<u64>,
    pub path: String,
    pub watch_id: String,
}

/// `fs/watch`'s answer: the path it resolved to.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsWatchResult {
    pub path: String,
}

/// `fs/unwatch`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsUnwatchParams {
    pub watch_id: String,
}

/// `fs.changed`: the watch that fired, and what it saw change.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsChangedNotification {
    pub watch_id: String,
    pub changed_paths: Vec<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDisplayParams {
    pub session_id: u64,
    pub turn_id: Option<u64>,
    pub call_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvisorConsultParams {
    pub session_id: u64,
    pub question: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvisorActiveParams {
    pub session_id: u64,
    pub active: bool,
}

#[derive(Default, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WarningsParams {
    pub configuration_only: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MentionSearchParams {
    pub search_id: u64,
    pub session_id: Option<u64>,
    pub query: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MentionSearchResults<T> {
    pub search_id: u64,
    pub query: String,
    pub matches: Vec<T>,
}

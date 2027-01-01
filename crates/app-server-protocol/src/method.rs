//! The method names, in one place: a rename breaks both sides at compile
//! time rather than at a connection.

// Client to server: the calls a client that drives an Agent makes.
pub const METHOD_INITIALIZE: &str = "initialize";

// Available only on an authenticated thread listener.
pub const METHOD_THREAD_LIST: &str = "thread/list";
pub const METHOD_THREAD_READ: &str = "thread/read";
pub const METHOD_THREAD_SEND: &str = "thread/send";
pub const METHOD_THREAD_RECEIPT: &str = "thread/receipt";
pub const METHOD_THREAD_WAIT: &str = "thread/wait";
pub const METHOD_THREAD_CREATE: &str = "thread/create";
pub const METHOD_THREAD_FORK: &str = "thread/fork";
pub const METHOD_THREAD_RENAME: &str = "thread/rename";
pub const METHOD_THREAD_ARCHIVE: &str = "thread/archive";

pub const METHOD_SESSION_CREATE: &str = "session/create";
pub const METHOD_SESSION_RESUME: &str = "session/resume";
pub const METHOD_SESSION_CONTROL: &str = "session/control";
pub const METHOD_SESSION_PROMPT: &str = "session/prompt";
pub const METHOD_SESSION_IMAGE_PREVIEW: &str = "session/image-preview";
pub const METHOD_SESSION_IMAGE_CHUNK: &str = "session/image-chunk";
pub const METHOD_SESSION_EXPORT: &str = "session/export";
pub const METHOD_SESSION_EXPORT_FILE: &str = "session/export-file";
pub const METHOD_SESSION_EXPORT_PATH: &str = "session/export-path";
pub const METHOD_SESSION_LAST_ANSWER: &str = "session/last-answer";
pub const METHOD_SESSION_RECAP: &str = "session/recap";
pub const METHOD_SESSION_COMPRESSION: &str = "session/compression";
pub const METHOD_SIDE_CREATE: &str = "side/create";
pub const METHOD_SIDE_CLOSE: &str = "side/close";
pub const METHOD_SIDE_LIST: &str = "side/list";
pub const METHOD_SIDE_PROMPT: &str = "side/prompt";
pub const METHOD_SESSION_COMPACT: &str = "session/compact";
pub const METHOD_INPUT_SUBMIT: &str = "session/input/submit";
pub const METHOD_INPUT_CHANGED: &str = "session.inputChanged";
pub const METHOD_INPUT_LIST: &str = "session/input/list";
pub const METHOD_INPUT_RELEASE: &str = "session/input/release";
pub const METHOD_SESSION_SHELL: &str = "session/shell";
pub const METHOD_SESSION_STEER: &str = "session/steer";
pub const METHOD_SESSION_CANCEL: &str = "session/cancel";
pub const METHOD_SESSION_EVENTS: &str = "session/events";
pub const METHOD_SESSION_SNAPSHOT: &str = "session/snapshot";
pub const METHOD_SESSION_INSTRUCTIONS: &str = "session/set-instructions-file";
pub const METHOD_SESSION_SET_MODEL: &str = "session/set-model";
pub const METHOD_SESSION_IMPLEMENT_PLAN: &str = "session/implement-plan";
pub const METHOD_SESSION_SET_MODE: &str = "session/set-mode";
pub const METHOD_SESSION_SET_ROLE: &str = "session/set-role";
pub const METHOD_SESSION_SET_EFFORT: &str = "session/set-effort";
pub const METHOD_SESSION_SET_PERMISSION_MODE: &str = "session/set-permission-mode";
pub const METHOD_SESSION_SET_SANDBOX_MODE: &str = "session/set-sandbox-mode";
pub const METHOD_SESSION_PERMISSION_MODES: &str = "session/permission-modes";
pub const METHOD_PERMISSIONS_APPROVE: &str = "permissions/approve";
pub const METHOD_PROVIDERS_MODELS: &str = "providers/models";
pub const METHOD_MODEL_FORGET: &str = "model/forget-learned";
pub const METHOD_PROVIDERS_REGISTRY: &str = "providers/registry";
pub const METHOD_MODEL_METADATA: &str = "model/metadata";
pub const METHOD_ROLES_LIST: &str = "roles/list";
pub const METHOD_BACKGROUND_CHANGED: &str = "background.changed";
pub const METHOD_BACKGROUND_TERMINALS: &str = "background/terminals";
pub const METHOD_BACKGROUND_STOP_TERMINALS: &str = "background/stop-terminals";
pub const METHOD_BACKGROUND_TASK_VIEW: &str = "background/task-view";
pub const METHOD_BACKGROUND_TERMINAL_OUTPUT: &str = "background/terminal-output";
pub const METHOD_BACKGROUND_CONTROL: &str = "background/control";
pub const METHOD_BACKGROUND_TASKS: &str = "background/tasks";
pub const METHOD_ADVISOR_STATUS: &str = "advisor/status";
pub const METHOD_ADVISOR_STATS: &str = "advisor/stats";
pub const METHOD_MEMORY_STATUS: &str = "memory/status";
pub const METHOD_MEMORY_CONTRIBUTION: &str = "memory/contribution";
pub const METHOD_MEMORY_SET_CONTRIBUTION: &str = "memory/set-contribution";
pub const METHOD_MEMORY_RESET: &str = "memory/reset";
pub const METHOD_SESSION_STATUS_VIEW: &str = "session/status-view";
pub const METHOD_SESSION_TITLE_SUGGEST: &str = "session/title-suggest";
pub const METHOD_SESSION_COMPOSER_PREDICTION: &str = "session/composer-prediction";
pub const METHOD_SESSION_COMPOSER_PREDICTION_CANCEL: &str = "session/composer-prediction-cancel";
pub const METHOD_ADVISOR_CONSULT: &str = "advisor/consult";
pub const METHOD_ADVISOR_ACTIVE: &str = "advisor/set-active";
pub const METHOD_SESSION_LIVE: &str = "session/live";
pub const METHOD_SESSION_THREAD_PROGRESS: &str = "session/thread-progress";
pub const METHOD_SESSION_THREAD_SEARCH: &str = "session/thread-search";
pub const METHOD_SESSION_LIST: &str = "session/list";
pub const METHOD_SESSION_FORK: &str = "session/fork";
pub const METHOD_SESSION_ARCHIVE: &str = "session/archive";
pub const METHOD_SESSION_RESTORE: &str = "session/restore";
pub const METHOD_SESSION_DELETE: &str = "session/delete";
pub const METHOD_SESSION_WORKING_DIRECTORY_GET: &str = "session/working-directory/get";
pub const METHOD_SESSION_WORKING_DIRECTORY_SET: &str = "session/working-directory/set";
pub const METHOD_APPROVAL_ANSWER: &str = "approval/answer";
pub const METHOD_QUESTION_ANSWER: &str = "question/answer";
pub const METHOD_PLUGINS_STATUS: &str = "plugins/status";
pub const METHOD_SKILLS_LIST: &str = "skills/list";
pub const METHOD_MCP_OAUTH_START: &str = "mcp/oauth/start";
pub const METHOD_MCP_OAUTH_COMPLETE: &str = "mcp/oauth/complete";
pub const METHOD_MCP_OAUTH_CANCEL: &str = "mcp/oauth/cancel";
pub const METHOD_MCP_SNAPSHOT: &str = "mcp/snapshot";
pub const METHOD_PACKAGES_STATUS: &str = "packages/status";
pub const METHOD_PACKAGES_GRANT_PERMISSIONS: &str = "packages/grant-permissions";
pub const METHOD_PACKAGES_SET_SETTINGS: &str = "packages/set-settings";
pub const METHOD_HOOKS_LIST: &str = "hooks/list";
pub const METHOD_FS_DIFF: &str = "fs/diff";
pub const METHOD_FS_ROOTS: &str = "fs/roots";
pub const METHOD_INTERFACE_THEMES: &str = "interface/themes";
pub const METHOD_INTERFACE_STATE: &str = "interface/state";
pub const METHOD_INTERFACE_PATCH: &str = "interface/patch";
pub const METHOD_HISTORY_FILE_REFERENCES: &str = "history/file-references";
pub const METHOD_HISTORY_PRESENTED_PAGE: &str = "history/presented-page";
pub const METHOD_HISTORY_TOOL_DISPLAY: &str = "history/tool-display";
pub const METHOD_HISTORY_OPEN: &str = "history/open";
pub const METHOD_HISTORY_TRANSCRIPT: &str = "history/transcript";
pub const METHOD_HISTORY_RECENT_MESSAGES: &str = "history/recent-messages";
pub const METHOD_SESSION_RENAME: &str = "session/rename";
pub const METHOD_SESSION_EDIT_FROM_TURN: &str = "session/edit-from-turn";
pub const METHOD_SETTINGS_CATALOG: &str = "settings/catalog";
pub const METHOD_TUI_PREFERENCES: &str = "settings/tui-preferences";
pub const METHOD_TUI_PATCH: &str = "settings/tui-patch";
pub const METHOD_SETTINGS_SECRET: &str = "settings/secret";
pub const METHOD_SETTINGS_VIEW: &str = "settings/view";
pub const METHOD_SETTINGS_WRITE: &str = "settings/write";
pub const METHOD_SETTINGS_ACTION: &str = "settings/action";
pub const METHOD_FS_READ: &str = "fs/read";
pub const METHOD_FS_LIST: &str = "fs/list";
pub const METHOD_FS_DOCUMENT_LINK: &str = "fs/document-link";
pub const METHOD_FS_RESOLVE_DIRECTORY: &str = "fs/resolve-directory";
pub const METHOD_FS_LIST_DIRECTORIES: &str = "fs/list-directories";
pub const METHOD_FS_WATCH: &str = "fs/watch";
pub const METHOD_FS_UNWATCH: &str = "fs/unwatch";
pub const METHOD_WORKTREE_AVAILABILITY: &str = "worktree/availability";
pub const METHOD_WORKTREE_LIST: &str = "worktree/list";
pub const METHOD_WORKTREE_REMOVE: &str = "worktree/remove";
pub const METHOD_WORKTREE_CREATE: &str = "worktree/create";
pub const METHOD_WORKTREE_BIND: &str = "worktree/bind";
pub const METHOD_REVIEW_TARGETS: &str = "review/targets";
pub const METHOD_REVIEW_CANCEL: &str = "review/cancel";
pub const METHOD_REVIEW_START: &str = "review/start";
pub const METHOD_GOAL_GET: &str = "goal/get";
pub const METHOD_GOAL_SET: &str = "goal/set";
pub const METHOD_GOAL_CLEAR: &str = "goal/clear";
pub const METHOD_GOAL_PAUSE: &str = "goal/pause";
pub const METHOD_GOAL_RESUME: &str = "goal/resume";
pub const METHOD_MANAGEMENT_APPLY: &str = "management/apply";
pub const METHOD_MAINTENANCE: &str = "system/maintenance";
pub const METHOD_SHUTDOWN: &str = "shutdown";
/// Interrupt work on the local daemon only.
pub const METHOD_DAEMON_FORCE_SHUTDOWN: &str = "daemon/forceShutdown";

// Server to client: notifications, which are not answered.
pub const METHOD_SESSION_EVENT: &str = "session.event";
pub const METHOD_SESSION_STATUS: &str = "session.status";
pub const METHOD_SESSION_CONTROL_LOST: &str = "session.controlLost";
pub const METHOD_SESSION_CONTROL_CHANGED: &str = "session.controlChanged";
pub const METHOD_SETTINGS_CHANGED: &str = "settings.changed";
pub const METHOD_INTERFACE_CHANGED: &str = "interface.changed";
pub const METHOD_SERVER_SHUTDOWN: &str = "server.shutdown";
pub const METHOD_MENTION_SEARCH: &str = "fs/mentionSearch";
pub const METHOD_EXTENSIONS_LIST: &str = "extensions/list";
pub const METHOD_EXTENSIONS_INVOKE: &str = "extensions/invoke";
pub const METHOD_STATUS_WIDGETS_LIST: &str = "extensions/status-widgets";
pub const METHOD_TRAJECTORY_CHANGED: &str = "trajectory/changed";
pub const METHOD_EXTENSIONS_CHANGED: &str = "extensions/changed";
pub const METHOD_STATUS_WIDGETS_CHANGED: &str = "extensions/statusWidgetsChanged";
pub const METHOD_MENTION_MATCHES: &str = "fs.mentionMatches";
pub const METHOD_FS_CHANGED: &str = "fs.changed";

// Server to client: requests, which are answered — the approvals and the
// questions the Agent needs a person, or the client acting for one, to
// settle. A client that did not say it handles them is never asked.
pub const METHOD_APPROVAL_REQUEST: &str = "approval/request";
pub const METHOD_QUESTION_ASK: &str = "question/ask";

/// The notifications a server sends.
pub const NOTIFICATIONS: &[&str] = &[
    METHOD_SESSION_EVENT,
    METHOD_SESSION_STATUS,
    METHOD_SESSION_CONTROL_LOST,
    METHOD_SESSION_CONTROL_CHANGED,
    METHOD_SETTINGS_CHANGED,
    METHOD_INTERFACE_CHANGED,
    METHOD_SERVER_SHUTDOWN,
    METHOD_FS_CHANGED,
    METHOD_MENTION_MATCHES,
    METHOD_TRAJECTORY_CHANGED,
    METHOD_EXTENSIONS_CHANGED,
    METHOD_STATUS_WIDGETS_CHANGED,
    METHOD_BACKGROUND_CHANGED,
    METHOD_INPUT_CHANGED,
];

/// The requests a server makes of its client, each answered once.
pub const REQUESTS_FROM_SERVER: &[&str] = &[METHOD_APPROVAL_REQUEST, METHOD_QUESTION_ASK];

pub const METHOD_DIAGNOSTICS_WARNINGS: &str = "diagnostics/warnings";

pub const METHOD_SESSION_CONTEXT: &str = "session/context";

pub const METHOD_SESSION_TRAJECTORY_PAGE: &str = "session/trajectory-page";
pub const METHOD_SESSION_TRAJECTORY_DETAIL: &str = "session/trajectory-detail";

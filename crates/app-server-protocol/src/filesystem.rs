//! Requests and results for workspace documents, directory watches and mention searches.

use serde::{Deserialize, Serialize};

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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentLinkParams {
    pub session_id: Option<u64>,
    pub document: String,
    pub link: String,
}

/// Resolve a working directory before a session has been created.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolveDirectoryParams {
    pub base: Option<String>,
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
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FsEntry>,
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

// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use std::path::PathBuf;

/// A single match result returned from the search.
///
/// * `path`  – Path to the matched file (relative to `root`).
/// * `indices` – The character indices of `path` that matched the query,
///   unique and sorted in ascending order, for highlighting.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMatch {
    pub path: PathBuf,
    pub absolute_path: PathBuf,
    pub is_image: bool,
    /// Whether `root` is the first workspace root, the one a relative path
    /// is read against.
    pub primary: bool,
    pub indices: Vec<u32>,
    pub is_dir: bool,
    pub score: i32,
}

impl FileMatch {
    /// What a mention of the file inserts: the path relative to the first
    /// root, or the whole path for a file in another root.
    pub fn mention(&self) -> String {
        if self.primary {
            self.path.to_string_lossy().into_owned()
        } else {
            self.absolute_path.to_string_lossy().into_owned()
        }
    }
}

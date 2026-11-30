//! Modified from OpenAI Codex af71942309 (Apache-2.0).

use super::model::ListMemoriesRequest;
use super::model::ListMemoriesResponse;
use super::model::MemoriesBackendError;
use super::model::MemoryEntry;
use super::model::MemoryEntryType;

use super::path::display_relative_path;
use super::path::read_sorted_dir_entries;
use super::path::reject_symlink;
use super::LocalMemoriesBackend;

pub(super) fn list(
    backend: &LocalMemoriesBackend,
    request: ListMemoriesRequest,
) -> Result<ListMemoriesResponse, MemoriesBackendError> {
    let max_results = request.max_results.clamp(1, 2000);
    let root = backend.view(request.path.as_deref());
    let start = backend.resolve_scoped_path(request.path.as_deref())?;
    let start_index = match request.cursor.as_deref() {
        Some(cursor) => cursor.parse::<usize>().map_err(|_| {
            MemoriesBackendError::invalid_cursor(cursor, "must be a non-negative integer")
        })?,
        None => 0,
    };
    let Some(metadata) = LocalMemoriesBackend::metadata_or_none(&start)? else {
        return Err(MemoriesBackendError::NotFound {
            path: request.path.unwrap_or_default(),
        });
    };
    reject_symlink(&display_relative_path(root, &start), &metadata)?;

    let mut entries = if metadata.is_file() {
        vec![MemoryEntry {
            path: display_relative_path(root, &start),
            entry_type: MemoryEntryType::File,
        }]
    } else if metadata.is_dir() {
        let mut entries = Vec::new();
        for (path, file_type) in read_sorted_dir_entries(&start)? {
            if backend.hidden(&path) || file_type.is_symlink() {
                continue;
            }

            let entry_type = if file_type.is_dir() {
                MemoryEntryType::Directory
            } else if file_type.is_file() {
                MemoryEntryType::File
            } else {
                continue;
            };
            entries.push(MemoryEntry {
                path: display_relative_path(root, &path),
                entry_type,
            });
        }
        if start == backend.root
            && backend.notes.as_ref().is_some_and(|notes| {
                notes
                    .join("extensions")
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_dir())
            })
        {
            entries.push(MemoryEntry {
                path: "extensions".into(),
                entry_type: MemoryEntryType::Directory,
            });
            entries.sort_by(|a, b| a.path.cmp(&b.path));
        }
        entries
    } else {
        Vec::new()
    };
    if start_index > entries.len() {
        return Err(MemoriesBackendError::invalid_cursor(
            start_index.to_string(),
            "exceeds result count",
        ));
    }

    let end_index = start_index.saturating_add(max_results).min(entries.len());
    let next_cursor = (end_index < entries.len()).then(|| end_index.to_string());
    let truncated = next_cursor.is_some();
    Ok(ListMemoriesResponse {
        path: request.path,
        entries: entries.drain(start_index..end_index).collect(),
        next_cursor,
        truncated,
    })
}

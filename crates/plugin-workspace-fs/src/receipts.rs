//! Project the committed prefix, including an overwritten destination or a move whose unlink failed.
use hanafubuki_agent_contracts::{
    AgentPatchFile, AgentPatchHunkStart, AgentPatchLine, AgentPatchLineKind, AgentPatchOperation,
    AgentPatchPreview, AgentToolDisplayMetadata,
};
use hanafubuki_agent_workspace_fs::{preview_patch, PatchMutationResult};
use serde_json::Value;
use similar::{ChangeTag, TextDiff};

pub(crate) fn patch_metadata(
    applied: &PatchMutationResult,
    arguments: &Value,
    failure: Option<&str>,
) -> AgentToolDisplayMetadata {
    let starts: Vec<Vec<_>> = applied
        .hunk_starts
        .iter()
        .map(|file| {
            file.iter()
                .map(|s| AgentPatchHunkStart {
                    old_line: s.old_line,
                    new_line: s.new_line,
                })
                .collect()
        })
        .collect();
    let needs_receipt = failure.is_some()
        || arguments.get("cd").is_some()
        || applied.inexact
        || applied
            .changes
            .iter()
            .any(|c| c.after.is_none() || c.overwritten.is_some());
    // An Add can replace existing text. A later Update to the same path has
    // a preimage too, so match operations by position in the committed prefix.
    let proposed = if needs_receipt
        || (!applied.added.is_empty() && applied.changes.iter().any(|c| c.before.is_some()))
    {
        crate::presenter::patch(arguments)
            .map(|patch| preview_patch(patch).files)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let overwrote = proposed.iter().zip(&applied.changes).any(|(file, change)| {
        file.operation == AgentPatchOperation::Add && change.before.is_some()
    });
    if !needs_receipt && !overwrote {
        return AgentToolDisplayMetadata {
            patch_hunk_starts: Some(starts),
            ..Default::default()
        };
    }
    let mut files = Vec::new();
    for (index, (mut file, change)) in proposed.into_iter().zip(&applied.changes).enumerate() {
        if let Some(overwritten) = &change.overwritten {
            let mut old = file.clone();
            old.path = file.moved_to.clone().unwrap_or_else(|| change.path.clone());
            old.moved_to = None;
            old.operation = AgentPatchOperation::Delete;
            text_delta(&mut old, overwritten, "");
            files.push(old);
        }
        let partial_move = file.moved_to.is_some() && change.moved_to.is_none();
        if partial_move {
            // Only the write to the destination committed.
            file.path = file.moved_to.take().unwrap_or_else(|| change.path.clone());
            file.operation = AgentPatchOperation::Add;
        }
        if partial_move
            || file.operation == AgentPatchOperation::Delete
            || file.operation == AgentPatchOperation::Add && change.before.is_some()
        {
            if file.operation == AgentPatchOperation::Add && change.before.is_some() {
                file.operation = AgentPatchOperation::Update;
            }
            text_delta(
                &mut file,
                change.before.as_deref().unwrap_or(""),
                change.after.as_deref().unwrap_or(""),
            );
        } else if let Some(starts) = starts.get(index) {
            file.hunk_starts = starts.clone();
        }
        files.push(file);
    }
    if applied.inexact {
        if let Some(file) = files.last_mut() {
            file.lines.push(AgentPatchLine {
                kind: AgentPatchLineKind::Marker,
                text: "The recorded diff may be incomplete.".into(),
            });
        }
    }
    AgentToolDisplayMetadata {
        applied_patch: Some(AgentPatchPreview {
            files,
            error: failure.map(str::to_owned),
        }),
        ..Default::default()
    }
}

fn text_delta(file: &mut AgentPatchFile, before: &str, after: &str) {
    file.lines.clear();
    file.hunk_starts.clear();
    file.added = 0;
    file.removed = 0;
    file.omitted_lines = 0;
    let diff = TextDiff::from_lines(before, after);
    for group in diff.grouped_ops(3) {
        if let Some(first) = group
            .first()
            .filter(|_| file.operation == AgentPatchOperation::Update)
        {
            file.hunk_starts.push(AgentPatchHunkStart {
                old_line: first.old_range().start as u64 + 1,
                new_line: first.new_range().start as u64 + 1,
            });
            push(file, AgentPatchLineKind::Hunk, "");
        }
        for op in &group {
            for change in diff.iter_changes(op) {
                let kind = match change.tag() {
                    ChangeTag::Equal => AgentPatchLineKind::Context,
                    ChangeTag::Delete => {
                        file.removed += 1;
                        AgentPatchLineKind::Removed
                    }
                    ChangeTag::Insert => {
                        file.added += 1;
                        AgentPatchLineKind::Added
                    }
                };
                push(file, kind, change.value().trim_end_matches(['\r', '\n']));
            }
        }
    }
}

fn push(file: &mut AgentPatchFile, kind: AgentPatchLineKind, text: &str) {
    if file.lines.len() < hanafubuki_agent_workspace_fs::MAX_PREVIEW_LINES {
        file.lines.push(AgentPatchLine {
            kind,
            text: text.replace('\0', "␀"),
        });
    } else {
        file.omitted_lines += 1;
    }
}

#[cfg(test)]
mod tests;

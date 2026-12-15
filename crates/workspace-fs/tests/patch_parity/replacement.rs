//! Replacing an entire file is an ordered unlink and create, not an in-place overwrite.

use super::{apply, Clock};
use hanafubuki_agent_approval::{ApprovalContext, ApprovalDecisionSource, ApprovalService};
use hanafubuki_agent_workspace_fs::{
    preview_patch, preview_streaming_patch, ApplyPatchRequest, PatchPreviewOperation,
    WorkspaceFsError, WorkspaceFsPolicy, WorkspaceFsRequest, WorkspaceFsResult, WorkspaceFsService,
};
use std::{fs, sync::Arc, time::Duration};

fn request(patch: &str) -> WorkspaceFsRequest {
    WorkspaceFsRequest::ApplyPatch(ApplyPatchRequest {
        patch: patch.into(),
    })
}

fn service(root: &std::path::Path) -> WorkspaceFsService {
    WorkspaceFsService::new(WorkspaceFsPolicy::rooted_at(root, []).unwrap())
}

fn authorize(
    service: &WorkspaceFsService,
    request: &WorkspaceFsRequest,
) -> hanafubuki_agent_approval::AuthorizedAction {
    ApprovalService::new(Arc::new(Clock))
        .authorize(
            service.prepare(request).unwrap().action().clone(),
            &ApprovalContext::from_canonical_bytes("replacement".into(), b"turn").unwrap(),
            Duration::from_secs(30),
            ApprovalDecisionSource::FullAccess,
        )
        .unwrap()
}

#[test]
fn ordered_replacement_keeps_the_approved_and_applied_changes() {
    for (middle, body, bytes) in [
        ("", "+new contents\n", "new contents\n"),
        ("", "", ""),
        ("", "+\n", "\n"),
        (
            "*** Update File: other\n@@\n-one\n+two\n",
            "+猫\r\n+終  \r\n+\r\n",
            "猫\n終  \n\n",
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("notes.txt");
        let other = tmp.path().join("other");
        fs::write(&file, "prior\r\nno terminator").unwrap();
        fs::write(&other, "one\n").unwrap();
        let service = service(tmp.path());
        let patch = format!("*** Begin Patch\n*** Delete File: notes.txt\n{middle}*** Add File: ./notes.txt\n{body}*** End Patch");
        let req = request(&patch);
        let expected = preview_patch(&patch);
        let approval = authorize(&service, &req);
        let expected_count = if middle.is_empty() {
            "1 file"
        } else {
            "2 files"
        };
        assert!(approval.action().summary.ends_with(expected_count));
        assert_eq!(approval.action().patch_preview.as_ref(), Some(&expected));
        assert_eq!(
            expected.files.first().unwrap().operation,
            PatchPreviewOperation::Delete
        );
        assert_eq!(
            expected.files.last().unwrap().operation,
            PatchPreviewOperation::Add
        );
        assert_eq!(preview_streaming_patch(&patch), expected);
        assert_eq!(fs::read(&file).unwrap(), b"prior\r\nno terminator");
        let WorkspaceFsResult::PatchApplied(result) = service
            .execute(&req, Some(&approval), &Default::default())
            .unwrap()
        else {
            panic!("expected receipt")
        };
        assert_eq!(fs::read(&file).unwrap(), bytes.as_bytes());
        assert_eq!(
            fs::read_to_string(other).unwrap(),
            if middle.is_empty() { "one\n" } else { "two\n" }
        );
        assert_eq!(result.deleted, result.added);
        assert_eq!(result.added.len(), 1);
        assert_eq!(result.changes.len(), expected.files.len());
        assert_eq!(result.hunk_starts.len(), expected.files.len());
        assert_eq!(
            result.changes[0].before.as_deref(),
            Some("prior\r\nno terminator")
        );
        assert_eq!(result.changes[0].after, None);
        let add = result.changes.last().unwrap();
        assert_eq!(add.before, None);
        assert_eq!(add.after.as_deref(), Some(bytes));
    }
}

#[test]
fn incomplete_stream_and_stale_or_absent_approval_never_replace() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("notes");
    fs::write(&file, "original").unwrap();
    let service = service(tmp.path());
    let prefix = "*** Begin Patch\n*** Delete File: notes\n*** Add File: notes\n+first\n+unfin";
    let preview = preview_streaming_patch(prefix);
    assert!(preview.error.is_none());
    assert_eq!(preview.files.len(), 2);
    assert_eq!(preview.files[1].added, 1);
    assert_eq!(preview.files[1].lines[0].text, "first");
    assert!(service.prepare(&request(prefix)).is_err());
    let req = request(&format!("{prefix}ished\n*** End Patch"));
    let approval = authorize(&service, &req);
    assert!(matches!(
        service.execute(&req, None, &Default::default()),
        Err(WorkspaceFsError::ApprovalRequired)
    ));
    assert_eq!(fs::read(&file).unwrap(), b"original");
    fs::write(&file, "modified").unwrap();
    assert!(matches!(
        service.execute(&req, Some(&approval), &Default::default()),
        Err(WorkspaceFsError::ApprovalMismatch)
    ));
    assert_eq!(fs::read(&file).unwrap(), b"modified");
}

#[test]
fn repeated_primaries_moves_and_invalid_later_hunks_fail_before_unlink() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("a");
    let other = tmp.path().join("b");
    fs::write(&file, "original\n").unwrap();
    fs::write(&other, "one\n").unwrap();
    fs::create_dir(tmp.path().join("dir")).unwrap();
    let delete = "*** Delete File: a\n";
    let add = "*** Add File: dir/../a\n+new\n";
    let move_to = "*** Update File: b\n*** Move to: ./a\n@@\n-one\n+two\n";
    for body in [
        format!("{delete}{delete}"),
        format!("{add}{add}"),
        format!("{add}{delete}"),
        format!("{delete}{add}{add}"),
        format!("{delete}{add}{delete}"),
        format!("{delete}{move_to}{add}"),
        format!("{delete}{add}{move_to}"),
        format!("{move_to}{delete}{add}"),
        format!("{delete}{add}*** Update File: b\n@@\n-absent\n+wrong\n"),
        "*** Delete File: missing\n*** Add File: missing\n+oops\n".to_owned(),
    ] {
        let patch = format!("*** Begin Patch\n{body}*** End Patch");
        assert!(
            service(tmp.path()).prepare(&request(&patch)).is_err(),
            "{patch}"
        );
        assert_eq!(fs::read(&file).unwrap(), b"original\n");
        assert_eq!(fs::read(&other).unwrap(), b"one\n");
        assert!(!tmp.path().join("missing").exists());
    }
    apply(
        tmp.path(),
        &format!("*** Begin Patch\n{delete}{add}*** End Patch"),
    )
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"new\n");
}

#[cfg(unix)]
#[test]
fn replacement_unlinks_only_the_named_entry_and_obeys_link_policy() {
    let tmp = tempfile::tempdir().unwrap();
    let original = tmp.path().join("original");
    let file = tmp.path().join("notes");
    fs::write(&original, "unchanged").unwrap();
    let patch =
        "*** Begin Patch\n*** Delete File: notes\n*** Add File: notes\n+fresh\n*** End Patch";
    std::os::unix::fs::symlink("original", &file).unwrap();
    let restricted = service(tmp.path()).with_patch_link_following(false);
    assert!(super::apply_service(&restricted, patch).is_err());
    assert!(file.is_symlink());
    apply(tmp.path(), patch).unwrap();
    assert!(!file.is_symlink());
    assert_eq!(fs::read(&file).unwrap(), b"fresh\n");
    assert_eq!(fs::read(&original).unwrap(), b"unchanged");
    fs::remove_file(&file).unwrap();
    fs::hard_link(&original, &file).unwrap();
    apply(tmp.path(), patch).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"fresh\n");
    assert_eq!(fs::read(&original).unwrap(), b"unchanged");
}

#[test]
fn a_move_to_the_source_entry_rejects_the_entire_patch() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("dir")).unwrap();
    let original = tmp.path().join("a");
    fs::write(&original, "A\n").unwrap();
    for target in ["a", "./a", "dir/../a"] {
        let patch = format!(
            "*** Begin Patch\n*** Add File: earlier\n+1\n*** Update File: a\n*** Move to: {target}\n@@\n-A\n+B\n*** End Patch"
        );
        assert!(matches!(
            service(tmp.path()).prepare(&request(&patch)),
            Err(WorkspaceFsError::InvalidRequest(msg)) if msg.contains("to itself")
        ));
        assert!(!tmp.path().join("earlier").exists());
        assert_eq!(fs::read(&original).unwrap(), b"A\n");
    }
}

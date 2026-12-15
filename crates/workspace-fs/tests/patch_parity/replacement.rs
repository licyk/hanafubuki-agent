//! One approval covers every step, including repeated edits to a single directory entry.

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
fn missing_sources_and_invalid_later_hunks_fail_before_unlink() {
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
        format!("{delete}*** Update File: a\n@@\n-original\n+two\n"),
        format!("{add}*** Update File: a\n@@\n-original\n+bad\n"),
        format!("{move_to}*** Delete File: b\n"),
        format!("{move_to}*** Update File: b\n@@\n-one\n+bad\n"),
        format!("{move_to}*** Update File: a\n@@\n-original\n+bad\n"),
        "*** Update File: a\n@@\n-original\n+two\n@@\n-two\n+three\n".to_owned(),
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
        "*** Begin Patch\n*** Delete File: notes\n*** Add File: notes\n+fresh\n*** Update File: ./notes\n@@\n-fresh\n+final\n*** End Patch";
    std::os::unix::fs::symlink("original", &file).unwrap();
    let restricted = service(tmp.path()).with_patch_link_following(false);
    assert!(super::apply_service(&restricted, patch).is_err());
    assert!(file.is_symlink());
    apply(tmp.path(), patch).unwrap();
    assert!(!file.is_symlink());
    assert_eq!(fs::read(&file).unwrap(), b"final\n");
    assert_eq!(fs::read(&original).unwrap(), b"unchanged");
    fs::remove_file(&file).unwrap();
    fs::hard_link(&original, &file).unwrap();
    apply(tmp.path(), patch).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"final\n");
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

#[test]
fn create_and_edit_twice_uses_one_approval_and_never_writes_a_bad_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let service = service(dir.path());
    let sequence = |from: &str| {
        request(&format!(
            "*** Begin Patch\n\
         *** Add File: notes.txt\n+A\n\
         *** Update File: ./notes.txt\n@@\n-A\n+B\n\
         *** Update File: notes.txt\n@@\n-{from}\n+C\n\
         *** End Patch"
        ))
    };
    assert!(matches!(
        service.prepare(&sequence("A")),
        Err(WorkspaceFsError::PreimageMismatch(_))
    ));
    let req = sequence("B");
    let review = authorize(&service, &req);
    assert!(review.action().summary.ends_with("1 file"));
    assert_eq!(
        review.action().patch_preview.as_ref().unwrap().files.len(),
        3
    );
    assert!(matches!(
        service.execute(&req, None, &Default::default()),
        Err(WorkspaceFsError::ApprovalRequired)
    ));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    let WorkspaceFsResult::PatchApplied(applied) = service
        .execute(&req, Some(&review), &Default::default())
        .unwrap()
    else {
        panic!("expected applied changes")
    };
    assert_eq!(fs::read(dir.path().join("notes.txt")).unwrap(), b"C\n");
    assert_eq!(
        applied.hunk_starts.iter().map(Vec::len).collect::<Vec<_>>(),
        [0, 1, 1]
    );
    let edits = applied
        .changes
        .iter()
        .map(|c| (c.before.as_deref(), c.after.as_deref()))
        .collect::<Vec<_>>();
    assert_eq!(
        edits,
        [
            (None, Some("A\n")),
            (Some("A\n"), Some("B\n")),
            (Some("B\n"), Some("C\n"))
        ]
    );
}

#[test]
fn overwrites_and_removals_observe_the_last_edit() {
    let add = "*** Add File: a\n+text\n";
    let update = "*** Update File: a\n@@\n-old\n+text\n";
    let delete = "*** Delete File: ./a\n";
    for (first, second, result) in [
        (add, "*** Add File: a\n+other\n", Some("other\n")),
        (update, "*** Add File: a\n+other\n", Some("other\n")),
        (add, delete, None),
        (update, delete, None),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a");
        if first == update {
            fs::write(&path, "old").unwrap();
        }
        let service = service(tmp.path());
        let req = request(&format!("*** Begin Patch\n{first}{second}*** End Patch"));
        let review = authorize(&service, &req);
        assert!(review.action().summary.ends_with("1 file"));
        let WorkspaceFsResult::PatchApplied(applied) = service
            .execute(&req, Some(&review), &Default::default())
            .unwrap()
        else {
            panic!("expected applied changes")
        };
        assert_eq!(applied.changes.len(), 2);
        assert_eq!(applied.changes[0].after.as_deref(), Some("text\n"));
        assert_eq!(applied.changes[1].before.as_deref(), Some("text\n"));
        assert_eq!(applied.changes[1].after.as_deref(), result);
        assert_eq!(path.exists(), result.is_some());
        if let Some(body) = result {
            assert_eq!(fs::read_to_string(&path).unwrap(), body);
        }
    }
}

#[test]
fn interleaved_moves_bind_the_original_sources_and_keep_destinations_out_of_the_count() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let a = root.join("a");
    let b = root.join("b");
    let c = root.join("c");
    fs::write(&a, "A\nkeep\n").unwrap();
    fs::write(&c, "to remove").unwrap();
    let req = request(
        "*** Begin Patch\n\
         *** Update File: a\n*** Move to: b\n@@\n-A\n+B\n\
         *** Delete File: c\n\
         *** Add File: a\n+again\n\
         *** Update File: ./b\n@@\n-B\n+C\n\
         *** Update File: b\n*** Move to: c\n@@\n-C\n+D\n\
         *** Update File: ./c\n*** Move to: last\n@@\n-D\n+E\n\
         *** End Patch",
    );
    let service = service(root);
    let review = authorize(&service, &req);
    assert!(review.action().summary.ends_with("3 files"));
    assert!(!b.exists());
    fs::write(&a, "A\nedit\n").unwrap();
    assert!(matches!(
        service.execute(&req, Some(&review), &Default::default()),
        Err(WorkspaceFsError::ApprovalMismatch)
    ));
    assert!(!b.exists());
    assert_eq!(fs::read(&a).unwrap(), b"A\nedit\n");
    assert_eq!(fs::read(&c).unwrap(), b"to remove");
    let review = authorize(&service, &req);
    let WorkspaceFsResult::PatchApplied(applied) = service
        .execute(&req, Some(&review), &Default::default())
        .unwrap()
    else {
        panic!("expected applied changes")
    };
    assert_eq!(fs::read(&a).unwrap(), b"again\n");
    assert!(!b.exists());
    assert!(!c.exists());
    assert_eq!(fs::read(root.join("last")).unwrap(), b"E\nedit\n");
    assert_eq!(applied.changes.len(), 6);
    assert_eq!(applied.changes[3].before.as_deref(), Some("B\nedit\n"));
    assert_eq!(applied.changes[4].overwritten, None);
    assert_eq!(applied.changes[5].before.as_deref(), Some("D\nedit\n"));
}

#[test]
fn authorization_binds_intermediate_order_and_the_external_move_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    fs::create_dir(&root).unwrap();
    let service = service(&root);
    let sequence = |first: &str, second: &str, destination: &str| {
        request(&format!(
            "*** Begin Patch\n\
         *** Add File: a\n+{first}\n\
         *** Add File: a\n+{second}\n\
         *** Add File: a\n+move\n\
         *** Update File: a\n*** Move to: ../{destination}\n@@\n-move\n+final\n\
         *** End Patch"
        ))
    };
    let req = sequence("A", "B", "outside");
    let review = authorize(&service, &req);
    assert_eq!(
        review.action().risk,
        hanafubuki_agent_approval::ApprovalRiskClass::Critical
    );
    assert!(review.action().summary.contains("1 file, writing outside"));
    assert!(review.action().summary.ends_with("outside"));
    for other in [sequence("B", "A", "outside"), sequence("A", "B", "other")] {
        assert!(matches!(
            service.execute(&other, Some(&review), &Default::default()),
            Err(WorkspaceFsError::ApprovalMismatch)
        ));
    }
    assert!(!tmp.path().join("outside").exists());
    assert!(!tmp.path().join("other").exists());
    assert!(!root.join("a").exists());
    service
        .execute(&req, Some(&review), &Default::default())
        .unwrap();
    assert_eq!(fs::read(tmp.path().join("outside")).unwrap(), b"final\n");
    assert!(!root.join("a").exists());
}

#[cfg(unix)]
#[test]
fn a_redirected_alias_invalidates_approval_and_unlink_ends_shared_edits() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let service = service(root);
    let link = root.join("alias");
    for file in ["original", "other"] {
        fs::write(root.join(file), "A\n").unwrap();
    }
    symlink("original", &link).unwrap();
    let req = request(
        "*** Begin Patch\n\
         *** Update File: alias\n@@\n-A\n+B\n\
         *** Update File: original\n@@\n-B\n+C\n\
         *** Delete File: alias\n\
         *** Add File: alias\n+fresh\n\
         *** Update File: alias\n@@\n-fresh\n+D\n\
         *** Update File: original\n@@\n-C\n+E\n\
         *** End Patch",
    );
    let review = authorize(&service, &req);
    assert!(link.is_symlink());
    service
        .execute(&req, Some(&review), &Default::default())
        .unwrap();
    assert_eq!(fs::read(root.join("original")).unwrap(), b"E\n");
    assert_eq!(fs::read(&link).unwrap(), b"D\n");
    assert!(!link.is_symlink());

    fs::remove_file(&link).unwrap();
    fs::write(root.join("original"), "A\n").unwrap();
    symlink("original", &link).unwrap();
    let req = request(
        "*** Begin Patch\n\
         *** Update File: alias\n@@\n-A\n+B\n\
         *** Update File: alias\n@@\n-B\n+C\n\
         *** End Patch",
    );
    let review = authorize(&service, &req);
    fs::remove_file(&link).unwrap();
    symlink("other", &link).unwrap();
    assert!(matches!(
        service.execute(&req, Some(&review), &Default::default()),
        Err(WorkspaceFsError::ApprovalMismatch)
    ));
    assert_eq!(fs::read(root.join("original")).unwrap(), b"A\n");
    assert_eq!(fs::read(root.join("other")).unwrap(), b"A\n");
    assert!(link.is_symlink());
}

#[test]
fn overwritten_bytes_are_not_read_as_the_next_source() {
    for original in [b"different".as_slice(), &[0xff, 0xfe]] {
        for replace in [
            "*** Add File: b\n+middle\n",
            "*** Update File: a\n*** Move to: b\n@@\n-A\n+middle\n",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let b = tmp.path().join("b");
            fs::write(tmp.path().join("a"), "A\n").unwrap();
            fs::write(&b, original).unwrap();
            let service = service(tmp.path());
            if std::str::from_utf8(original).is_err() {
                for edit in ["*** Update File: b\n@@\n+text\n", "*** Delete File: b\n"] {
                    let patch = request(&format!("*** Begin Patch\n{edit}*** End Patch"));
                    assert!(service.prepare(&patch).is_err());
                }
            }
            let patch = request(&format!(
                "*** Begin Patch\n{replace}*** Update File: b\n@@\n-middle\n+final\n*** End Patch"
            ));
            let review = authorize(&service, &patch);
            let WorkspaceFsResult::PatchApplied(applied) = service
                .execute(&patch, Some(&review), &Default::default())
                .unwrap()
            else {
                panic!("expected applied changes")
            };
            let original = std::str::from_utf8(original).ok();
            let first = &applied.changes[0];
            if first.moved_to.is_some() {
                assert_eq!(first.overwritten.as_deref(), original);
            } else {
                assert_eq!(first.before.as_deref(), original);
            }
            assert_eq!(applied.inexact, original.is_none());
            assert_eq!(applied.changes[1].before.as_deref(), Some("middle\n"));
            assert_eq!(fs::read(b).unwrap(), b"final\n");
        }
    }
}

#[test]
fn later_hunks_keep_the_current_bytes_and_line_endings() {
    for (before, expected) in [
        ("", "C\n"),
        ("A", "C\n"),
        ("A\r\n", "C\r\n"),
        ("A\r\nline\nlast", "C\r\nline\nlast\r\n"),
        ("A\n落花\0夏\r\n", "C\n落花\0夏\r\n"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        fs::write(&a, before).unwrap();
        let initial = if before.is_empty() { "" } else { "-A\n" };
        let patch=format!("*** Begin Patch\n*** Update File: a\n@@\n{initial}+B\n*** Update File: ./a\n@@\n-B\n+C\n*** End Patch");
        apply(tmp.path(), &patch).unwrap();
        assert_eq!(fs::read(&a).unwrap(), expected.as_bytes());
    }
}

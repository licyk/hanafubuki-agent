use super::*;
use hanafubuki_agent_workspace_fs::{WorkspaceFsError, WorkspaceFsPolicy, WorkspaceFsService};

#[test]
fn partial_overwrite_persists_only_committed_display_with_visible_nul() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("file"), b"old\n").unwrap();
    let service = WorkspaceFsService::new(WorkspaceFsPolicy::rooted_at(root.path(), []).unwrap());
    let patch =
        "*** Begin Patch\n*** Add File: file\n+hello\0\n*** Delete File: missing\n*** End Patch";
    let Err(WorkspaceFsError::PatchFailed { reason, applied }) =
        service.apply_standalone_patch(patch, &Default::default())
    else {
        panic!("expected partial failure")
    };
    let metadata = patch_metadata(&applied, &Value::from(patch), Some(&reason));
    let serialized = serde_json::to_value(&metadata).unwrap();
    let replay: AgentToolDisplayMetadata = serde_json::from_value(serialized).unwrap();
    let preview = replay.applied_patch.unwrap();
    assert_eq!(preview.error.as_deref(), Some(reason.as_str()));
    assert_eq!(preview.files.len(), 1);
    assert_eq!(preview.files[0].removed, 1);
    assert!(preview.files[0].lines.iter().any(|l| l.text == "hello␀"));
    assert_eq!(
        std::fs::read(root.path().join("file")).unwrap(),
        b"hello\0\n"
    );
}

#[test]
fn creation_followed_by_edits_only_needs_offsets_until_an_add_overwrites() {
    let root = tempfile::tempdir().unwrap();
    let service = WorkspaceFsService::new(WorkspaceFsPolicy::rooted_at(root.path(), []).unwrap());
    let prefix = "*** Begin Patch\n\
         *** Add File: notes\n+A\n\
         *** Update File: notes\n@@\n-A\n+B\n\
         *** Update File: notes\n@@\n-B\n+C\n";
    let patch = format!("{prefix}*** End Patch");
    let applied = service
        .apply_standalone_patch(&patch, &Default::default())
        .unwrap();
    let receipt = patch_metadata(&applied, &Value::from(patch), None);
    assert!(receipt.applied_patch.is_none());
    let offsets = receipt.patch_hunk_starts.unwrap();
    assert!(offsets[0].is_empty());
    assert_eq!(offsets[1][0].old_line, 1);
    assert_eq!(offsets[2][0].new_line, 1);

    std::fs::remove_file(root.path().join("notes")).unwrap();
    let overwrite = format!("{prefix}*** Add File: notes\n+replacement\n*** End Patch");
    let applied = service
        .apply_standalone_patch(&overwrite, &Default::default())
        .unwrap();
    let receipt = patch_metadata(&applied, &Value::from(overwrite), None);
    let files = receipt.applied_patch.unwrap().files;
    assert_eq!(files.len(), 4);
    assert_eq!(files[0].operation, AgentPatchOperation::Add);
    for (file, (before, after)) in
        files[1..]
            .iter()
            .zip([("A", "B"), ("B", "C"), ("C", "replacement")])
    {
        assert_eq!(file.operation, AgentPatchOperation::Update);
        assert_eq!(file.hunk_starts[0].old_line, 1);
        assert_eq!(file.lines[1].text, before);
        assert_eq!(file.lines[2].text, after);
    }
}

#[test]
fn a_move_overwrite_and_later_failure_keep_the_committed_steps_in_order() {
    let root = tempfile::tempdir().unwrap();
    let service = WorkspaceFsService::new(WorkspaceFsPolicy::rooted_at(root.path(), []).unwrap());
    std::fs::write(root.path().join("b"), "old\n").unwrap();
    let patch = "*** Begin Patch\n\
                 *** Add File: a\n+A\n\
                 *** Update File: a\n*** Move to: b\n@@\n-A\n+B\n\
                 *** Update File: b\n@@\n-B\n+C\n\
                 *** Delete File: b\n\
                 *** Delete File: b\n\
                 *** End Patch";
    let Err(WorkspaceFsError::PatchFailed { reason, applied }) =
        service.apply_standalone_patch(patch, &Default::default())
    else {
        panic!("expected the second deletion to fail")
    };
    let receipt = patch_metadata(&applied, &Value::from(patch), Some(&reason));
    let preview = receipt.applied_patch.unwrap();
    assert_eq!(preview.error, Some(reason));
    let [added, overwritten, moved, edited, deleted] = preview.files.as_slice() else {
        panic!("{preview:?}")
    };
    assert_eq!(added.lines[0].text, "A");
    assert_eq!(overwritten.operation, AgentPatchOperation::Delete);
    assert_eq!(overwritten.path, "b");
    assert_eq!(overwritten.lines[0].text, "old");
    assert_eq!(moved.moved_to.as_deref(), Some("b"));
    assert_eq!(moved.lines[2].text, "B");
    assert_eq!(edited.lines[2].text, "C");
    assert_eq!(edited.hunk_starts[0].new_line, 1);
    assert_eq!(deleted.operation, AgentPatchOperation::Delete);
    assert_eq!(deleted.lines[0].text, "C");
    assert!(!root.path().join("b").exists());
}

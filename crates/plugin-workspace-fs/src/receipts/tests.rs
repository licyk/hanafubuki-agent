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

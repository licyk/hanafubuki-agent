use super::*;

#[test]
fn a_failure_after_parent_creation_or_a_partial_write_is_inexact() {
    let root = tempfile::tempdir().unwrap();
    let policy = WorkspaceFsPolicy::rooted_at(root.path(), []).unwrap();
    let patch = "*** Begin Patch\n*** Add File: parent/new\n+abc\n*** End Patch";
    let service = crate::test_support::service_with_publish_failures(policy.clone(), 1);
    let Err(WorkspaceFsError::PatchFailed { applied, .. }) =
        service.apply_standalone_patch(patch, &Default::default())
    else {
        panic!("expected partial result");
    };
    assert!(applied.inexact && applied.changes.is_empty());
    assert!(root.path().join("parent").is_dir());
    assert!(!root.path().join("parent/new").exists());
    let service = crate::test_support::service_with_partial_write_failure(policy);
    let Err(WorkspaceFsError::PatchFailed { applied, .. }) =
        service.apply_standalone_patch(patch, &Default::default())
    else {
        panic!("expected partial write");
    };
    assert!(applied.inexact && applied.changes.is_empty());
    assert_eq!(fs::read(root.path().join("parent/new")).unwrap(), b"abc\n");
}

struct CancelAfterWrite(CancellationToken);
impl AtomicPublishHook for CancelAfterWrite {
    fn before_publish(&self, _: &Path, _: &Path) -> Result<(), String> {
        Ok(())
    }
    fn after_write_chunk(&self, _: &Path, _: usize) -> Result<(), String> {
        self.0.cancel();
        Ok(())
    }
}

#[test]
fn a_move_cancelled_after_writing_reports_only_its_destination() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("source"), "old\n").unwrap();
    fs::write(root.path().join("dest"), "previous\n").unwrap();
    let cancel = CancellationToken::default();
    let service = WorkspaceFsService::with_publish_hook(
        WorkspaceFsPolicy::rooted_at(root.path(), []).unwrap(),
        Arc::new(CancelAfterWrite(cancel.clone())),
    );
    let patch="*** Begin Patch\n*** Update File: source\n*** Move to: dest\n@@\n-old\n+new\n*** End Patch";
    let Err(WorkspaceFsError::PatchFailed { applied, .. }) =
        service.apply_standalone_patch(patch, &cancel)
    else {
        panic!("expected move prefix");
    };
    assert_eq!(applied.added, ["dest"]);
    assert_eq!(applied.hunk_starts.len(), 1);
    assert!(applied.hunk_starts[0].is_empty());
    assert!(applied.modified.is_empty() && applied.deleted.is_empty());
    assert_eq!(applied.changes[0].before.as_deref(), Some("previous\n"));
    assert_eq!(fs::read(root.path().join("source")).unwrap(), b"old\n");
    assert_eq!(fs::read(root.path().join("dest")).unwrap(), b"new\n");
}

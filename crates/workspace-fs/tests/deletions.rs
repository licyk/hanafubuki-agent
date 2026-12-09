//! What a delete reports of what it removed: a file's size, and the lines
//! of it when it was text.

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_approval::{
    ApprovalClock, ApprovalContext, ApprovalDecisionSource, ApprovalService,
};
use hanafubuki_agent_foundation::cancellation::CancellationToken;
use hanafubuki_agent_workspace_fs::{
    DeletePathRequest, WorkspaceFsPolicy, WorkspaceFsRequest, WorkspaceFsResult, WorkspaceFsService,
};
use tempfile::TempDir;

#[derive(Default)]
struct TestClock;

impl ApprovalClock for TestClock {
    fn now_millis(&self) -> u128 {
        1
    }
}

fn delete(service: &WorkspaceFsService, path: &str, recursive: bool) -> WorkspaceFsResult {
    let request = WorkspaceFsRequest::DeletePath(DeletePathRequest {
        path: path.to_string(),
        recursive,
    });
    let prepared = service.prepare(&request).unwrap();
    let context =
        ApprovalContext::from_canonical_bytes("fs-call".to_string(), b"session-1").unwrap();
    let authorized = ApprovalService::new(Arc::new(TestClock))
        .authorize(
            prepared.action().clone(),
            &context,
            Duration::from_secs(30),
            ApprovalDecisionSource::FullAccess,
        )
        .unwrap();
    service
        .execute(&request, Some(&authorized), &CancellationToken::default())
        .unwrap()
}

#[test]
fn a_deleted_file_reports_the_lines_a_text_file_had() {
    let temp = TempDir::new().unwrap();
    let policy =
        WorkspaceFsPolicy::rooted_at(temp.path(), std::iter::empty::<std::path::PathBuf>())
            .unwrap();
    let service = WorkspaceFsService::new(policy);
    let removed_lines = |name: &str, content: &[u8]| {
        fs::write(temp.path().join(name), content).unwrap();
        match delete(&service, name, false) {
            WorkspaceFsResult::PathDeleted(deleted) => {
                assert_eq!(deleted.bytes, Some(content.len()), "{name}");
                deleted.removed_lines
            }
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        removed_lines("ten.txt", b"1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n"),
        Some(10)
    );
    // A last line without its ending is still a line.
    assert_eq!(
        removed_lines("unterminated.txt", b"one\ntwo\nthree"),
        Some(3)
    );
    assert_eq!(removed_lines("one.txt", b"one"), Some(1));
    assert_eq!(removed_lines("empty.txt", b""), Some(0));
    // A NUL in its first bytes makes it binary, whose lines mean nothing.
    assert_eq!(
        removed_lines("image.png", b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"),
        None
    );
}

#[test]
fn a_deleted_directory_reports_no_lines() {
    let temp = TempDir::new().unwrap();
    let policy =
        WorkspaceFsPolicy::rooted_at(temp.path(), std::iter::empty::<std::path::PathBuf>())
            .unwrap();
    let service = WorkspaceFsService::new(policy);
    fs::create_dir_all(temp.path().join("tree/deep")).unwrap();
    fs::write(temp.path().join("tree/deep/a.txt"), "one\ntwo\n").unwrap();
    let WorkspaceFsResult::PathDeleted(deleted) = delete(&service, "tree", true) else {
        panic!("a deleted directory")
    };
    assert_eq!(deleted.bytes, None);
    assert_eq!(deleted.removed_lines, None);
    assert!(!temp.path().join("tree").exists());
}

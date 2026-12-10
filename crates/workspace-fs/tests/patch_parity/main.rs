//! Scenarios derived from OpenAI Codex e03a040551 (Apache-2.0).
use hanafubuki_agent_approval::{
    ApprovalClock, ApprovalContext, ApprovalDecisionSource, ApprovalService,
};
use hanafubuki_agent_workspace_fs::{
    ApplyPatchRequest, WorkspaceFsPolicy, WorkspaceFsRequest, WorkspaceFsService,
};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::Path, sync::Arc, time::Duration};

#[derive(Deserialize)]
struct Scenario {
    name: String,
    success: bool,
    input: BTreeMap<String, String>,
    patch: String,
    expected: BTreeMap<String, String>,
}

struct Clock;
impl ApprovalClock for Clock {
    fn now_millis(&self) -> u128 {
        1
    }
}

fn apply(root: &Path, patch: &str) -> Result<(), Box<dyn std::error::Error>> {
    let service = WorkspaceFsService::new(WorkspaceFsPolicy::rooted_at(root, [])?);
    let request = WorkspaceFsRequest::ApplyPatch(ApplyPatchRequest {
        patch: patch.into(),
    });
    let prepared = service.prepare(&request)?;
    let approval = ApprovalService::new(Arc::new(Clock)).authorize(
        prepared.action().clone(),
        &ApprovalContext::from_canonical_bytes("parity".into(), b"turn")?,
        Duration::from_secs(30),
        ApprovalDecisionSource::FullAccess,
    )?;
    service.execute(&request, Some(&approval), &Default::default())?;
    Ok(())
}

fn files(root: &Path, directory: &Path, out: &mut BTreeMap<String, String>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(root, &path, out)
        } else {
            out.insert(
                path.strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/"),
                fs::read_to_string(path).unwrap(),
            );
        }
    }
}

#[test]
fn codex_scenarios_through_agent_approval() {
    let cases: Vec<Scenario> = serde_json::from_str(include_str!("scenarios.json")).unwrap();
    for case in cases {
        let dir = tempfile::tempdir().unwrap();
        for (name, data) in &case.input {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
        let result = apply(dir.path(), &case.patch);
        assert_eq!(result.is_ok(), case.success, "{}: {result:?}", case.name);
        let mut actual = BTreeMap::new();
        files(dir.path(), dir.path(), &mut actual);
        let expected = if case.name.starts_with("015_") {
            case.input
        } else {
            case.expected
        };
        assert_eq!(actual, expected, "{}", case.name);
    }
}

#[test]
fn patch_decodes_only_sources_that_need_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    fs::write(&path, [255, 254]).unwrap();
    let delete = "*** Begin Patch\n*** Delete File: data\n*** End Patch";
    assert!(apply(dir.path(), delete)
        .unwrap_err()
        .to_string()
        .contains("data"));
    apply(
        dir.path(),
        "*** Begin Patch\n*** Environment ID: local\n*** Add File: data\n+a\0b\n*** End Patch",
    )
    .unwrap();
    apply(
        dir.path(),
        "*** Begin Patch\n*** Update File: data\n@@\n+end\n*** End Patch",
    )
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"a\0b\nend\n");
    apply(dir.path(), delete).unwrap();
}

#[test]
fn operations_observe_the_preceding_move_or_delete() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    fs::write(&a, "x\na\n").unwrap();
    fs::write(&b, "x\nb\n").unwrap();
    apply(dir.path(),"*** Begin Patch\n*** Update File: a\n*** Move to: b\n@@\n-a\n+moved\n*** Update File: b\n@@\n-x\n+new\n*** End Patch").unwrap();
    assert!(!a.exists());
    assert_eq!(fs::read(&b).unwrap(), b"new\nmoved\n");
    fs::write(&a, "old\n").unwrap();
    apply(dir.path(),"*** Begin Patch\n*** Delete File: a\n*** Update File: b\n*** Move to: a\n@@\n new\n*** End Patch").unwrap();
    assert!(!b.exists());
    assert_eq!(fs::read(a).unwrap(), b"new\nmoved\n");
}

#[test]
fn standalone_applies_all_scenarios_and_reports_partial_changes() {
    let cases: Vec<Scenario> = serde_json::from_str(include_str!("scenarios.json")).unwrap();
    for case in cases {
        let dir = tempfile::tempdir().unwrap();
        for (name, data) in &case.input {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
        let service =
            WorkspaceFsService::new(WorkspaceFsPolicy::rooted_at(dir.path(), []).unwrap());
        let result = service.apply_standalone_patch(&case.patch, &Default::default());
        assert_eq!(result.is_ok(), case.success, "{}: {result:?}", case.name);
        if case.name.starts_with("015_") {
            let Err(hanafubuki_agent_workspace_fs::WorkspaceFsError::PatchFailed {
                applied, ..
            }) = result
            else {
                panic!("expected partial patch")
            };
            assert_eq!(applied.added, ["created.txt"]);
            assert!(!applied.inexact);
        }
        let mut actual = BTreeMap::new();
        files(dir.path(), dir.path(), &mut actual);
        assert_eq!(actual, case.expected, "{}", case.name);
    }
}

#[cfg(unix)]
#[test]
fn writes_preserve_hard_links_and_delete_unlinks_the_named_entry() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    fs::write(&b, "old\n").unwrap();
    fs::hard_link(&b, &a).unwrap();
    apply(
        dir.path(),
        "*** Begin Patch\n*** Update File: a\n@@\n-old\n+new\n*** End Patch",
    )
    .unwrap();
    assert_eq!(fs::read(&b).unwrap(), b"new\n");
    fs::remove_file(&a).unwrap();
    std::os::unix::fs::symlink("b", &a).unwrap();
    let no_follow = WorkspaceFsService::new(WorkspaceFsPolicy::rooted_at(dir.path(), []).unwrap())
        .with_patch_link_following(false);
    let delete = "*** Begin Patch\n*** Delete File: a\n*** End Patch";
    assert!(no_follow
        .apply_standalone_patch(delete, &Default::default())
        .is_err());
    apply(dir.path(), delete).unwrap();
    assert!(!a.try_exists().unwrap());
    assert_eq!(fs::read(b).unwrap(), b"new\n");
}

#[test]
fn bound_environments_keep_separate_approval_paths_and_sandbox_policy() {
    let local = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let service = WorkspaceFsService::new(WorkspaceFsPolicy::rooted_at(local.path(), []).unwrap())
        .with_patch_environments(
            [(
                "build".into(),
                WorkspaceFsPolicy::rooted_at(other.path(), []).unwrap(),
            )]
            .into(),
        )
        .unwrap()
        .with_patch_writable_roots(Some(vec![]));
    let request = |header: &str| {
        WorkspaceFsRequest::ApplyPatch(ApplyPatchRequest {
            patch: format!("*** Begin Patch\n{header}*** Add File: out\n+server\n*** End Patch"),
        })
    };
    assert!(service.prepare(&request("")).is_err());
    assert!(service
        .prepare(&request("*** Environment ID: unknown\n"))
        .is_err());
    let req = request("*** Environment ID: build\n");
    let action = service.prepare(&req).unwrap().action().clone();
    assert!(action.sandbox_escalation.is_some());
    let auth = ApprovalService::new(Arc::new(Clock))
        .authorize(
            action,
            &ApprovalContext::from_canonical_bytes("patch".into(), b"env").unwrap(),
            Duration::from_secs(30),
            ApprovalDecisionSource::FullAccess,
        )
        .unwrap();
    assert!(service
        .execute(
            &request("*** Environment ID: local\n"),
            Some(&auth),
            &Default::default()
        )
        .is_err());
    service
        .execute(&req, Some(&auth), &Default::default())
        .unwrap();
    assert_eq!(fs::read(other.path().join("out")).unwrap(), b"server\n");
    assert!(!local.path().join("out").exists());
}

use hanafubuki_agent_contracts::ToolCallValidationError;
use hanafubuki_agent_workspace_fs::{
    ApplyPatchRequest, ReadFileRequest, WorkspaceFsRequest, DEFAULT_READ_LINES,
    DEFAULT_READ_PAGE_BYTES,
};
use serde_json::json;

use super::parse;
use crate::tool::FsToolKind;

#[test]
fn filesystem_tools_are_typed_bounded_contracts_without_raw_escape_hatches() {
    let cases = [
        (
            FsToolKind::ReadFile,
            json!({"path": "README.md", "offset": 3, "limit": 40}),
        ),
        (
            FsToolKind::ApplyPatch,
            json!({"patch": "*** Begin Patch\n*** Update File: notes.txt\n@@\n-a\n+b\n*** End Patch"}),
        ),
    ];
    for (kind, arguments) in cases {
        let (request, notes) = parse(kind, &arguments).unwrap();
        assert!(notes.is_empty());
        // Path resolution and approval are the domain's: an extra key is
        // ignored and changes nothing, so the model cannot hand in a
        // pre-approved or pre-resolved target.
        for forbidden in ["approved", "canonicalPath", "actionDigest", "recursiveGlob"] {
            let mut forged = arguments.clone();
            forged[forbidden] = json!(true);
            assert_eq!(parse(kind, &forged).unwrap().0, request);
        }
    }
}

#[test]
fn limits_out_of_range_are_clamped_to_their_bounds_with_a_note() {
    let (request, notes) = parse(
        FsToolKind::ReadFile,
        &json!({"path": "x", "offset": 0, "limit": 0}),
    )
    .unwrap();
    assert_eq!(
        request,
        WorkspaceFsRequest::ReadFile(ReadFileRequest {
            path: "x".to_string(),
            offset: 1,
            limit: 1,
            max_bytes: DEFAULT_READ_PAGE_BYTES,
        })
    );
    assert_eq!(
        notes.notes(),
        [
            "offset 0 is below its minimum; 1 was used",
            "limit 0 is below its minimum; 1 was used",
        ]
    );
    assert_eq!(
        parse(FsToolKind::ReadFile, &json!({"path": "x", "limit": "lots"}))
            .map(|(request, _)| request)
            .unwrap_err()
            .to_string(),
        "invalid tool argument limit: must be an integer"
    );
}

#[test]
fn omitted_or_null_limits_take_their_defaults_without_widening_containment() {
    // The path is passed through as given: the domain resolves and contains
    // it, so defaults never change which path is checked.
    let (request, notes) = parse(
        FsToolKind::ReadFile,
        &json!({"path": "../outside", "offset": null, "limit": null}),
    )
    .unwrap();
    assert!(notes.is_empty());
    assert_eq!(
        request,
        WorkspaceFsRequest::ReadFile(ReadFileRequest {
            path: "../outside".to_string(),
            offset: 1,
            limit: DEFAULT_READ_LINES,
            max_bytes: DEFAULT_READ_PAGE_BYTES,
        })
    );
    assert!(parse(FsToolKind::ReadFile, &json!({"path": "x"})).is_ok());
    assert_eq!(
        parse(FsToolKind::ReadFile, &json!({"limit": 4})).map(|(request, _)| request),
        Err(ToolCallValidationError::MissingArgument("path"))
    );
}

#[test]
fn apply_patch_accepts_freeform_and_function_wrapped_codex_patches() {
    let patch = "*** Begin Patch\n*** Add File: notes.txt\n+hello\n*** End Patch";
    let expected = WorkspaceFsRequest::ApplyPatch(ApplyPatchRequest {
        patch: patch.to_string(),
    });
    assert_eq!(
        parse(FsToolKind::ApplyPatch, &json!(patch)).unwrap().0,
        expected
    );
    assert_eq!(
        parse(FsToolKind::ApplyPatch, &json!({"patch": patch}))
            .unwrap()
            .0,
        expected
    );
    // An extra key is ignored; the patch alone says what is written.
    assert_eq!(
        parse(
            FsToolKind::ApplyPatch,
            &json!({"patch": patch, "path": "x"})
        )
        .unwrap()
        .0,
        expected
    );
}

/// An `Add File` hunk with no `+` lines creates an empty file, so the one
/// writer covers that case too.
#[test]
fn apply_patch_can_create_an_empty_file() {
    let empty = "*** Begin Patch\n*** Add File: pkg/__init__.py\n*** End Patch";
    assert!(parse(FsToolKind::ApplyPatch, &json!(empty)).is_ok());
}
#[test]
fn read_file_tolerates_legacy_parameters_and_unknown_keys() {
    let args = json!({"path": "a.rs", "startLine": 3, "endLine": 7});
    assert!(matches!(
        parse(FsToolKind::ReadFile, &args).unwrap().0,
        WorkspaceFsRequest::ReadFile(ReadFileRequest {
            offset: 3,
            limit: 5,
            ..
        })
    ));
    // Old byte-paging calls and arbitrary unknown keys never reject a call.
    for old in [
        json!({"path": "a.rs", "offset": 1024, "maxBytes": 4096, "lineNumbers": true}),
        json!({"path": "a.rs", "startLine": 4, "offset": 999, "futureKey": "anything"}),
        json!({"path": "a.rs", "startLine": "bad-type-but-ignored", "offset": 2}),
    ] {
        assert!(parse(FsToolKind::ReadFile, &old).is_ok(), "{old}");
    }
    assert_eq!(
        parse(
            FsToolKind::ReadFile,
            &json!({"path": "a.rs", "startLine": 4, "offset": 999})
        )
        .unwrap()
        .0,
        WorkspaceFsRequest::ReadFile(ReadFileRequest {
            path: "a.rs".to_string(),
            offset: 4,
            limit: DEFAULT_READ_LINES,
            max_bytes: DEFAULT_READ_PAGE_BYTES,
        })
    );
}

/// The four tools that left the plugin are no longer kinds; the plugin's
/// registered set is exactly read_file and apply_patch.
#[test]
fn only_read_file_and_apply_patch_remain() {
    assert_eq!(
        FsToolKind::ALL.map(|kind| format!("{kind:?}")),
        ["ReadFile".to_string(), "ApplyPatch".to_string()]
    );
}

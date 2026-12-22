use hanafubuki_agent_contracts::ToolCallValidationError;
use hanafubuki_agent_workspace_fs::{
    ApplyPatchRequest, ReadFileRequest, ReadFileStart, WorkspaceFsRequest,
};
use serde_json::json;

use super::parse;
use crate::tool::FsToolKind;

#[test]
fn filesystem_tools_are_typed_bounded_contracts_without_raw_escape_hatches() {
    let cases = [
        (
            FsToolKind::ReadFile,
            json!({"path": "README.md", "offset": 0, "maxBytes": 4096}),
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
        &json!({"path": "x", "offset": 134217729_u64, "maxBytes": 262145}),
    )
    .unwrap();
    assert_eq!(
        request,
        WorkspaceFsRequest::ReadFile(ReadFileRequest {
            path: "x".to_string(),
            start: ReadFileStart::Offset(134217728),
            end_line: None,
            max_bytes: 262144,
            line_numbers: false,
        })
    );
    assert_eq!(
        notes.notes(),
        [
            "offset 134217729 is above its maximum; 134217728 was used",
            "maxBytes 262145 is above its maximum; 262144 was used",
        ]
    );
    // Asking for line numbers is passed through as given.
    let (request, _) = parse(
        FsToolKind::ReadFile,
        &json!({"path": "x", "offset": 0, "maxBytes": 4, "lineNumbers": true}),
    )
    .unwrap();
    assert!(matches!(
        request,
        WorkspaceFsRequest::ReadFile(ReadFileRequest {
            line_numbers: true,
            ..
        })
    ));
    // A limit that is not a number is an error naming the field.
    assert_eq!(
        parse(
            FsToolKind::ReadFile,
            &json!({"path": "x", "offset": 0, "maxBytes": "lots"})
        )
        .map(|(request, _)| request)
        .unwrap_err()
        .to_string(),
        "invalid tool argument maxBytes: must be an integer"
    );
}

#[test]
fn omitted_or_null_limits_take_their_defaults_without_widening_containment() {
    // The path is passed through as given: the domain resolves and contains
    // it, so defaults never change which path is checked.
    let (request, notes) = parse(
        FsToolKind::ReadFile,
        &json!({"path": "../outside", "offset": null, "maxBytes": null}),
    )
    .unwrap();
    assert!(notes.is_empty());
    assert_eq!(
        request,
        WorkspaceFsRequest::ReadFile(ReadFileRequest {
            path: "../outside".to_string(),
            start: ReadFileStart::Offset(0),
            end_line: None,
            max_bytes: 65536,
            line_numbers: false,
        })
    );
    assert!(parse(FsToolKind::ReadFile, &json!({"path": "x"})).is_ok());
    assert_eq!(
        parse(FsToolKind::ReadFile, &json!({"maxBytes": 4})).map(|(request, _)| request),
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
fn read_file_accepts_a_line_range_without_byte_arguments() {
    let args = json!({"path": "a.rs", "startLine": 3, "endLine": 7});
    assert!(matches!(
        parse(FsToolKind::ReadFile, &args).unwrap().0,
        WorkspaceFsRequest::ReadFile(ReadFileRequest {
            start: ReadFileStart::Line(3),
            end_line: Some(7),
            max_bytes: 65536,
            ..
        })
    ));
    let mut ambiguous = args;
    ambiguous["offset"] = json!(0);
    assert!(parse(FsToolKind::ReadFile, &ambiguous)
        .unwrap_err()
        .to_string()
        .contains("either offset or startLine"));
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

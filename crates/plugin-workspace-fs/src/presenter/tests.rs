use hanafubuki_agent_contracts::ToolResult;
use hanafubuki_agent_contracts::{AgentPatchLine, AgentPatchLineKind, AgentPatchOperation};
use hanafubuki_agent_tool_contracts::ToolOutputContent;
use serde_json::json;

use super::*;

const PRESENTER: FsPresenter = FsPresenter { streaming: true };

const PATCH: &str = "*** Begin Patch\n*** Update File: src/lib.rs\n@@\n-old\n+new\n*** Add File: src/new.rs\n+fn main() {}\n*** End Patch";

fn output(value: Value) -> ToolOutput {
    ToolResult::success(value).output
}

#[test]
fn a_read_shows_its_text_numbered_from_the_line_it_starts_on() {
    let arguments = json!({ "path": "src/lib.rs", "offset": 1, "limit": 50 });
    let legacy_read = |offset: u64, start_line: Option<u64>| {
        let mut read = json!({
            "type": "file_read", "path": "/w/src/lib.rs", "content": "fn a() {}\n",
            "sha256": "00", "offset": offset, "nextOffset": offset + 10, "bytes": 10,
            "totalBytes": 30, "truncated": true
        });
        if let Some(start_line) = start_line {
            read["startLine"] = json!(start_line);
        }
        output(read)
    };
    let start_line = |output: &ToolOutput| match PRESENTER.display(READ_FILE, &arguments, output) {
        Some(AgentToolDisplay::FileRead { start_line, .. }) => start_line,
        other => panic!("a read shows as one: {other:?}"),
    };

    assert_eq!(
        PRESENTER.subject(READ_FILE, &arguments).as_deref(),
        Some("src/lib.rs")
    );
    assert_eq!(
        PRESENTER.display(READ_FILE, &arguments, &legacy_read(0, Some(1))),
        Some(AgentToolDisplay::FileRead {
            path: "/w/src/lib.rs".to_string(),
            start_line: Some(1),
            text: "fn a() {}\n".to_string(),
            truncated: true,
        })
    );
    assert_eq!(start_line(&legacy_read(10, Some(4))), Some(4));
    // A read recorded before the reader counted lines: numbered only from
    // the start.
    assert_eq!(start_line(&legacy_read(0, None)), Some(1));
    assert_eq!(start_line(&legacy_read(10, None)), None);

    // A read this build committed carries numbered text, no structured copy.
    let rendered = ToolOutput {
        content: vec![ToolOutputContent::Text {
            text: "4\tfn a() {}\n5\tfn b() {}\n\n(Showing lines 4-5 of 20; offset=6 goes on.)"
                .into(),
        }],
        structured_content: None,
        is_error: false,
    };
    assert_eq!(
        PRESENTER.display(READ_FILE, &arguments, &rendered),
        Some(AgentToolDisplay::FileRead {
            path: "src/lib.rs".to_string(),
            start_line: Some(4),
            text: "fn a() {}\nfn b() {}".to_string(),
            truncated: true,
        })
    );

    // Argument notes arrive as a separate text item and stay out of the body.
    let with_notes = ToolOutput {
        content: vec![
            rendered.content[0].clone(),
            ToolOutputContent::Text {
                text: "Argument notes: offset 0 is below its minimum; 1 was used.".into(),
            },
        ],
        structured_content: None,
        is_error: false,
    };
    assert_eq!(
        PRESENTER.display(READ_FILE, &arguments, &with_notes),
        PRESENTER.display(READ_FILE, &arguments, &rendered),
    );

    let prose = ToolOutput {
        content: vec![ToolOutputContent::Text {
            text: "1\tintro\n2\t\n3\t(ordinary note)".into(),
        }],
        structured_content: None,
        is_error: false,
    };
    assert_eq!(
        PRESENTER.display(READ_FILE, &arguments, &prose),
        Some(AgentToolDisplay::FileRead {
            path: "src/lib.rs".to_string(),
            start_line: Some(1),
            text: "intro\n\n(ordinary note)".to_string(),
            truncated: false,
        })
    );
}

#[test]
fn unreadable_or_foreign_outputs_fall_back_without_panicking() {
    for bad in [
        json!({"type": "file_read"}),
        json!({"type": "file_read", "path": 42, "lines": "not an array"}),
        json!({"type": "directory_listing", "root": "."}),
        json!({"type": "file_written", "path": "a.txt"}),
    ] {
        assert_eq!(
            PRESENTER.display(READ_FILE, &json!({"path": "a.txt"}), &output(bad)),
            None
        );
    }
    for bad_text in [
        "no tabs here\n(Showing lines 1-1 of 2; offset=2 goes on.)",
        "abc\tdef",
    ] {
        let output = ToolOutput {
            content: vec![ToolOutputContent::Text {
                text: bad_text.into(),
            }],
            structured_content: None,
            is_error: false,
        };
        let shown = PRESENTER.display(READ_FILE, &json!({"path": "a.txt"}), &output);
        assert!(shown.is_none(), "{bad_text}");
    }
}

#[test]
fn a_patch_shows_its_diff_from_a_function_or_a_freeform_call() {
    let applied =
        output(json!({ "type": "patch_applied", "added": [], "modified": [], "deleted": [] }));
    for arguments in [json!({ "patch": PATCH }), Value::String(PATCH.to_string())] {
        assert_eq!(
            PRESENTER.subject(APPLY_PATCH, &arguments).as_deref(),
            Some("src/lib.rs and 1 more")
        );
        let Some(AgentToolDisplay::Patch { preview }) =
            PRESENTER.display(APPLY_PATCH, &arguments, &applied)
        else {
            panic!("a patch shows its diff");
        };
        assert_eq!(preview.error, None);
        assert_eq!(preview.files.len(), 2);
        assert_eq!(preview.files[0].operation, AgentPatchOperation::Update);
        assert_eq!(
            preview.files[0].lines.last(),
            Some(&AgentPatchLine {
                kind: AgentPatchLineKind::Added,
                text: "new".to_string(),
            })
        );
        assert_eq!(preview.files[1].added, 1);
    }
}

#[test]
fn a_failed_patch_takes_the_fallback_so_its_reason_shows() {
    let arguments = json!({ "patch": PATCH });
    let output = ToolResult::model_visible_error(json!({
        "error": "file preimage no longer matches the approved patch: src/lib.rs"
    }))
    .output;
    assert_eq!(PRESENTER.display(APPLY_PATCH, &arguments, &output), None);
}

#[test]
fn only_complete_patch_lines_appear_while_streaming() {
    assert!(!FsPresenter { streaming: false }.streams_input(APPLY_PATCH));
    assert!(PRESENTER.streams_input(APPLY_PATCH));
    assert!(!PRESENTER.streams_input(READ_FILE));
    assert!(PRESENTER.input_preview("*** Begin Pa").is_none());
    let input = "*** Begin Patch\n*** Add File: note.txt\n+one\n+incom";
    let Some(AgentToolDisplay::Patch { preview }) = PRESENTER.input_preview(input) else {
        panic!("missing provisional diff")
    };
    assert_eq!(preview.files[0].added, 1);
    assert_eq!(preview.files[0].lines[0].text, "one");
}

#[test]
fn a_replacement_has_one_subject_and_two_ordered_diff_entries() {
    let body = "*** Begin Patch\n*** Delete File: notes\n*** Add File: ./notes\n+whole\n";
    assert_eq!(
        PRESENTER
            .subject(APPLY_PATCH, &json!(format!("{body}*** End Patch")))
            .as_deref(),
        Some("notes")
    );
    let Some(AgentToolDisplay::Patch { preview }) =
        PRESENTER.input_preview(&format!("{body}+partial"))
    else {
        panic!("streaming patch")
    };
    assert_eq!(preview.files.len(), 2);
    assert_eq!(preview.files[0].operation, AgentPatchOperation::Delete);
    assert_eq!(preview.files[1].operation, AgentPatchOperation::Add);
    assert_eq!(preview.files[1].added, 1);
    assert_eq!(preview.files[1].lines[0].text, "whole");
}

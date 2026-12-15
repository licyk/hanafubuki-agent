//! The line numbers of an updated file's diff, end to end on the fake model
//! server: the model's patch updates two places of a file; the request after
//! it and the history's tool output carry the result as before, without the
//! positions; the display (live, and read back after a restart) has each
//! chunk's first line before and after the patch.

use super::colour::{reopen, run_reviewed_turn, transcript};
use super::*;
use serde_json::Value;

const ORIGINAL: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";

fn hunk_starts(display: &AgentToolDisplay) -> Vec<Vec<(u64, u64)>> {
    let AgentToolDisplay::Patch { preview } = display else {
        panic!("a patch: {display:?}");
    };
    preview
        .files
        .iter()
        .map(|file| {
            file.hunk_starts
                .iter()
                .map(|start| (start.old_line, start.new_line))
                .collect()
        })
        .collect()
}

#[tokio::test]
async fn an_applied_patch_numbers_its_diff_without_telling_the_model() {
    // A file of the person's, outside the application's own directories.
    let directory = std::env::temp_dir().join(format!(
        "hanafubuki-agent-patch-lines-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("notes.txt");
    std::fs::write(&file, ORIGINAL).unwrap();
    let patch = format!(
        "*** Begin Patch\n*** Update File: {}\n@@\n two\n-three\n+THREE\n+3\n@@\n six\n-seven\n+SEVEN\n*** End Patch",
        file.display()
    );
    let arguments = serde_json::to_string(&json!({ "patch": patch })).unwrap();
    let server = FakeServer::start(vec![
        (tool_events("apply_patch", &arguments), Duration::ZERO),
        (assistant_events("Patched."), Duration::ZERO),
    ])
    .await;
    let (service, paths, config) = service_with_config("patch-lines", |_, config| {
        configure_test_provider(config, &server.base_url, None);
    });
    let session = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();
    run_reviewed_turn(
        &service,
        session.id,
        "Patch it.",
        ApprovalUserDecision::AllowOnce,
    )
    .await;
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "one\ntwo\nTHREE\n3\nfour\nfive\nsix\nSEVEN\n"
    );

    let mut query = crate::trajectory::TrajectoryPageRequest::latest(session.id, 48);
    query.search = Some("+SEVEN".into());
    let page = service.trajectory_page(query).await.unwrap();
    assert!(
        page.rows
            .iter()
            .any(|row| row.kind == crate::trajectory::RowKind::Tool
                && page.matches.contains(&row.key))
    );
    // The model reads the result as before: the files it changed.
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    let second: Value = serde_json::from_slice(&requests[1].body).unwrap();
    let output = second["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call_output")
        .expect("the patch's output")
        .to_string();
    assert!(output.contains("modified"), "{output}");
    for hidden in ["hunk", "Hunk", "oldLine", "newLine"] {
        assert!(!output.contains(hidden), "{output}");
    }

    let items = transcript(&service, session.id);
    let Some(ConversationItem::ToolOutput {
        call_id,
        output,
        display_metadata,
        ..
    }) = items
        .iter()
        .find(|item| matches!(item, ConversationItem::ToolOutput { .. }))
    else {
        panic!("{items:#?}");
    };
    assert!(!serde_json::to_string(output).unwrap().contains("Line"));
    assert!(display_metadata.patch_hunk_starts.is_some());
    // `two` is line 2 before and after; `six` is line 6 before, 7 after
    // the first chunk added a line.
    let numbered = vec![vec![(2, 2), (6, 7)]];
    let shown = service.tool_display(session.id, call_id).unwrap().unwrap();
    assert_eq!(hunk_starts(shown.display.as_ref().unwrap()), numbered);
    let call_id = call_id.clone();
    // The export is the history's, as before.
    let export = service.export_session_markdown(session.id).unwrap();
    assert!(export.contains("apply_patch"), "{export}");
    for hidden in ["hunkStarts", "patchHunkStarts", "oldLine", "newLine"] {
        assert!(!export.contains(hidden), "{export}");
    }
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );

    // Read back from the history after a restart, as `/resume` does.
    let reopened = reopen(config, &paths).await;
    let shown = reopened
        .tool_display(session.id, &call_id)
        .unwrap()
        .unwrap();
    assert_eq!(hunk_starts(shown.display.as_ref().unwrap()), numbered);
    assert_eq!(
        reopened.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn shell_patch_partial_receipt_survives_reopening_and_pairs_with_the_function_call() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir(directory.path().join("directory")).unwrap();
    let args = json!({"workdir":directory.path(),"cmd":"applypatch <<'END'\n*** Begin Patch\n*** Add File: committed\n+saved\n*** Add File: directory\n+blocked\n*** End Patch\nEND"});
    let server = FakeServer::start(vec![
        (
            tool_events("exec_command", &args.to_string()),
            Duration::ZERO,
        ),
        (assistant_events("Partial."), Duration::ZERO),
    ])
    .await;
    let (service, paths, config) = service_with_config("partial-patch-replay", |_, config| {
        configure_test_provider(config, &server.base_url, None)
    });
    let session = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();
    run_reviewed_turn(
        &service,
        session.id,
        "Apply it.",
        ApprovalUserDecision::AllowOnce,
    )
    .await;
    assert_eq!(
        std::fs::read(directory.path().join("committed")).unwrap(),
        b"saved\n"
    );
    assert!(directory.path().join("directory").is_dir());
    let second: Value = serde_json::from_slice(&server.requests()[1].body).unwrap();
    let receipt = second["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call_output")
        .unwrap();
    let output = receipt.to_string();
    assert!(
        output.contains("committed") && output.contains("error"),
        "{output}"
    );
    assert!(!output.contains("appliedPatch"));
    let id = receipt["call_id"].as_str().unwrap();
    let shown = service
        .tool_display(session.id, id)
        .unwrap()
        .unwrap()
        .display
        .unwrap();
    let AgentToolDisplay::Patch { preview } = &shown else {
        panic!("{shown:?}")
    };
    assert_eq!(preview.files.len(), 1);
    assert_eq!(preview.files[0].path, "committed");
    assert!(preview.error.as_ref().unwrap().contains("directory"));
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let reopened = reopen(config, &paths).await;
    assert_eq!(
        reopened
            .tool_display(session.id, id)
            .unwrap()
            .unwrap()
            .display
            .unwrap(),
        shown
    );
    assert_eq!(
        reopened.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test]
async fn replacement_reviews_an_ordered_pair_and_replays_the_actual_deleted_text_only_if_approved()
{
    for decision in [ApprovalUserDecision::Deny, ApprovalUserDecision::AllowOnce] {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("notes.txt");
        std::fs::write(&file, "old tail").unwrap();
        let path = file.display();
        let patch=format!("*** Begin Patch\n*** Delete File: {path}\n*** Add File: {path}\n+new\n+text\n*** End Patch");
        let args = serde_json::to_string(&json!({"patch":patch})).unwrap();
        let server = FakeServer::start(vec![
            (tool_events("apply_patch", &args), Duration::ZERO),
            (assistant_events("Done."), Duration::ZERO),
        ])
        .await;
        let (service, paths, config) = service_with_config("replace-file", |_, config| {
            configure_test_provider(config, &server.base_url, None);
        });
        let session = service
            .create_session(AgentSessionMode::Default, None)
            .await
            .unwrap();
        let action = run_reviewed_turn(&service, session.id, "Replace the file.", decision).await;
        let proposed = action
            .patch_preview
            .expect("approval includes the proposed operations");
        let [delete, add] = proposed.files.as_slice() else {
            panic!("{proposed:?}")
        };
        assert_eq!(delete.operation, AgentPatchOperation::Delete);
        assert_eq!(add.operation, AgentPatchOperation::Add);
        assert_eq!(delete.path, add.path);
        assert_eq!(add.added, 2);
        let approved = decision == ApprovalUserDecision::AllowOnce;
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            if approved { "new\ntext\n" } else { "old tail" }
        );
        let items = transcript(&service, session.id);
        let (id, metadata) = items
            .iter()
            .find_map(|item| match item {
                ConversationItem::ToolOutput {
                    call_id,
                    display_metadata,
                    ..
                } => Some((call_id, display_metadata)),
                _ => None,
            })
            .expect("model received a tool outcome");
        if approved {
            let applied = metadata.applied_patch.as_ref().unwrap();
            assert_eq!(applied.files.len(), 2);
            assert_eq!(applied.files[0].removed, 1);
            assert_eq!(applied.files[0].lines[0].text, "old tail");
            assert_eq!(&applied.files[1], add);
            assert!(applied.error.is_none());
        } else {
            assert!(metadata.applied_patch.is_none());
        }
        assert_eq!(
            service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
            []
        );
        if approved {
            let reloaded = reopen(config, &paths).await;
            let shown = reloaded.tool_display(session.id, id).unwrap().unwrap();
            let Some(AgentToolDisplay::Patch { preview }) = shown.display else {
                panic!("missing diff")
            };
            assert_eq!(Some(preview), metadata.applied_patch);
            assert_eq!(
                reloaded.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
                []
            );
        }
        let _ = std::fs::remove_dir_all(paths.app_data_dir);
    }
}

#[tokio::test]
async fn one_review_covers_creation_and_two_edits_and_reopens_the_same_diff() {
    for decision in [ApprovalUserDecision::Deny, ApprovalUserDecision::AllowOnce] {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("notes.txt");
        let path = file.display();
        let alias = directory.path().join("./notes.txt");
        let patch = format!(
            "*** Begin Patch\n\
             *** Add File: {path}\n+A\n\
             *** Update File: {}\n@@\n-A\n+B\n\
             *** Update File: {path}\n@@\n-B\n+C\n\
             *** End Patch",
            alias.display(),
        );
        let args = json!({"patch": patch}).to_string();
        let server = FakeServer::start(vec![
            (tool_events("apply_patch", &args), Duration::ZERO),
            (assistant_events("Done."), Duration::ZERO),
        ])
        .await;
        let (service, paths, config) = service_with_config("ordered-patch", |_, config| {
            configure_test_provider(config, &server.base_url, None);
        });
        let session = service
            .create_session(AgentSessionMode::Default, None)
            .await
            .unwrap();
        let action =
            run_reviewed_turn(&service, session.id, "Create and edit notes.", decision).await;
        let events = service.events_since(session.id, None).unwrap().events;
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e.kind, AgentEventKind::ApprovalRequested { .. }))
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e.kind, AgentEventKind::ToolStarted { .. }))
                .count(),
            1
        );
        assert!(action.summary.contains("1 file"));
        let proposed = action.patch_preview.unwrap();
        assert_eq!(proposed.named_file_count(), 1);
        assert_eq!(proposed.files.len(), 3);
        assert_eq!(proposed.files[0].lines[0].text, "A");
        for (edit, (before, after)) in proposed.files[1..].iter().zip([("A", "B"), ("B", "C")]) {
            assert_eq!(edit.operation, AgentPatchOperation::Update);
            assert_eq!(edit.lines[1].text, before);
            assert_eq!(edit.lines[2].text, after);
        }

        let items = transcript(&service, session.id);
        let mut outcomes = items.iter().filter_map(|item| match item {
            ConversationItem::ToolOutput {
                call_id,
                display_metadata,
                ..
            } => Some((call_id, display_metadata)),
            _ => None,
        });
        let (id, metadata) = outcomes.next().expect("one tool outcome");
        assert!(outcomes.next().is_none());
        assert!(metadata.applied_patch.is_none());
        let shown = service
            .tool_display(session.id, id)
            .unwrap()
            .unwrap()
            .display
            .unwrap();
        let approved = decision == ApprovalUserDecision::AllowOnce;
        if approved {
            assert_eq!(std::fs::read(&file).unwrap(), b"C\n");
            let starts = metadata.patch_hunk_starts.as_ref().unwrap();
            assert_eq!(starts.len(), 3);
            assert_eq!(hunk_starts(&shown), [vec![], vec![(1, 1)], vec![(1, 1)]]);
            let AgentToolDisplay::Patch { mut preview } = shown.clone() else {
                panic!("{shown:?}")
            };
            for file in &mut preview.files {
                file.hunk_starts.clear();
            }
            assert_eq!(preview, proposed);
        } else {
            assert!(!file.exists());
            assert!(metadata.patch_hunk_starts.is_none());
            assert!(matches!(&shown, AgentToolDisplay::Fields { rows }
                if rows.iter().any(|(key, reason)| key == "error" && reason.contains("denied"))));
        }
        assert_eq!(
            service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
            []
        );
        let reopened = reopen(config, &paths).await;
        assert_eq!(
            reopened
                .tool_display(session.id, id)
                .unwrap()
                .unwrap()
                .display,
            Some(shown)
        );
        assert_eq!(file.exists(), approved);
        assert_eq!(
            reopened.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
            []
        );
        let _ = std::fs::remove_dir_all(paths.app_data_dir);
    }
}

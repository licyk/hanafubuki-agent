//! Patch previews: the entry the model writes while it is still streaming
//! an `apply_patch` call's input, and the call taking that entry over.

use std::sync::Arc;

use crate::test_support::{patch_file, patch_preview};

use super::entries::{tool_completed, tool_started, transcript};
use super::*;

/// The patch being written is its own entry, so the status line keeps
/// **Working**: one update repaints the entry in place, and the call that
/// starts takes that entry over rather than standing beside it.
#[test]
fn a_patch_preview_is_an_entry_of_its_own_beside_working() {
    let (mut chat, events) = chat_in(false);
    let mut entries = Vec::new();
    chat.handle_turn_update(TurnUpdate::Started);
    transcript(&events, &mut entries);
    entries.clear();

    let preview = patch_preview(vec![patch_file(
        "update",
        "src/lib.rs",
        None,
        "@@ 1 1\n context\n-old\n+new",
    )]);
    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: "call-patch".to_string(),
        preview: preview.clone(),
    });
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 1);
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("Previewing src/lib.rs (+1 -1)"), "{text}");
    assert!(text.contains("+new"), "{text}");
    assert!(text.contains("-old"), "{text}");
    // The status line still says Working, with nothing added under it.
    let shown = screen(&chat, 80);
    assert!(shown.contains("Working"), "{shown}");
    assert!(!shown.contains("Previewing"), "{shown}");

    // The next frame replaces the same entry, which the transcript keeps once.
    let revision = entries[0].revision();
    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: "call-patch".to_string(),
        preview: patch_preview(vec![patch_file(
            "update",
            "src/lib.rs",
            None,
            "@@ 1 1\n context\n-old\n+new\n+another",
        )]),
    });
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 1);
    assert_ne!(entries[0].revision(), revision);
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("(+2 -1)"), "{text}");
    assert!(text.contains("+another"), "{text}");

    // Its call started: the same entry is the call's now, the preview's
    // `Previewing` header gone with it.
    let preview_entry = entries[0].clone();
    tool_started(&mut chat, "call-patch", "apply_patch", None);
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 1, "the call takes the preview's entry over");
    assert!(Arc::ptr_eq(&entries[0], &preview_entry));
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("Editing files"), "{text}");
    assert!(!text.contains("Previewing"), "{text}");
}

/// A server may name a call only once it is done, so the preview's frames
/// went out under no id: the call still takes the preview's entry over,
/// which is what a `Previewing` header standing above `Added` would mean it
/// did not.
#[test]
fn an_apply_patch_call_ends_the_preview_it_runs() {
    let (mut chat, events) = chat_in(false);
    let mut entries = Vec::new();
    chat.handle_turn_update(TurnUpdate::Started);
    transcript(&events, &mut entries);
    entries.clear();
    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: String::new(),
        preview: patch_preview(vec![patch_file("update", "src/lib.rs", None, "+new")]),
    });
    transcript(&events, &mut entries);
    assert_eq!(entries.len(), 1);
    assert!(entries[0].transcript_animation_tick().is_some());

    tool_started(&mut chat, "call-served", "apply_patch", Some("src/lib.rs"));
    transcript(&events, &mut entries);
    assert_eq!(entries.len(), 1);
    let text = cell_text(entries[0].as_ref());
    assert!(!text.contains("Previewing"), "{text}");
    assert!(text.contains("src/lib.rs"), "{text}");

    // The call's own entry is live under the preview's: the call finishing
    // shows under it.
    tool_completed(
        &mut chat,
        "call-served",
        "Updated the following files: M src/lib.rs",
    );
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("Called apply_patch: src/lib.rs"), "{text}");
    assert!(text.contains("M src/lib.rs"), "{text}");
}

/// One assistant step may emit several `apply_patch` calls at once, and
/// their input streams interleave. Each call's preview is its own entry:
/// a frame of one call never finishes another's entry, and each call takes
/// its own entry over, so no `Previewing` header is left behind.
#[test]
fn interleaved_patch_previews_each_take_their_own_entry_over() {
    let (mut chat, events) = chat_in(false);
    let mut entries = Vec::new();
    chat.handle_turn_update(TurnUpdate::Started);
    transcript(&events, &mut entries);
    entries.clear();

    let preview = |path: &str, line: &str| {
        patch_preview(vec![patch_file(
            "update",
            path,
            None,
            &format!("@@ 1 1\n context\n-old\n+{line}"),
        )])
    };
    // Call a is being written; call b's frames arrive before a's are done.
    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: "call-a".to_string(),
        preview: preview("a.rs", "a1"),
    });
    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: "call-b".to_string(),
        preview: preview("b.rs", "b1"),
    });
    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: "call-a".to_string(),
        preview: preview("a.rs", "a2"),
    });
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 2, "one entry per call being written");
    let entry_a = entries[0].clone();
    let entry_b = entries[1].clone();
    assert!(cell_text(entries[0].as_ref()).contains("Previewing a.rs"));
    assert!(cell_text(entries[0].as_ref()).contains("+a2"));
    assert!(cell_text(entries[1].as_ref()).contains("Previewing b.rs"));

    // Call a starts: it takes its own entry over; b's entry stays its own.
    tool_started(&mut chat, "call-a", "apply_patch", Some("a.rs"));
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 2, "both entries stand");
    assert!(Arc::ptr_eq(&entries[0], &entry_a));
    assert!(Arc::ptr_eq(&entries[1], &entry_b));
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("Editing files"), "{text}");
    assert!(text.contains("a.rs"), "{text}");
    assert!(!text.contains("b.rs"), "{text}");
    assert!(cell_text(entries[1].as_ref()).contains("Previewing b.rs"));

    // Call b starts: it takes its own entry over too; nothing stays a preview.
    tool_started(&mut chat, "call-b", "apply_patch", Some("b.rs"));
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 2, "both entries stand");
    assert!(Arc::ptr_eq(&entries[1], &entry_b));
    let text = cell_text(entries[1].as_ref());
    assert!(text.contains("Editing files"), "{text}");
    assert!(text.contains("b.rs"), "{text}");
    assert!(
        entries
            .iter()
            .all(|entry| !cell_text(entry.as_ref()).contains("Previewing")),
        "no Previewing header stays: {entries:?}"
    );
}

/// A call takes only the preview of its own id over: one that never had a
/// preview (its frames were refused or never sent) gets its own entry and
/// leaves the other call's preview waiting for its own call.
#[test]
fn a_call_only_takes_the_preview_of_its_own_id_over() {
    let (mut chat, events) = chat_in(false);
    let mut entries = Vec::new();
    chat.handle_turn_update(TurnUpdate::Started);
    transcript(&events, &mut entries);
    entries.clear();

    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: "call-a".to_string(),
        preview: patch_preview(vec![patch_file("update", "a.rs", None, "+a")]),
    });
    transcript(&events, &mut entries);
    assert_eq!(entries.len(), 1);

    tool_started(&mut chat, "call-x", "apply_patch", None);
    transcript(&events, &mut entries);
    assert_eq!(entries.len(), 2, "x did not take a's preview");
    assert!(cell_text(entries[0].as_ref()).contains("Previewing a.rs"));
    let text = cell_text(entries[1].as_ref());
    assert!(text.contains("Editing files"), "{text}");
    assert!(!text.contains("a.rs"), "{text}");

    tool_started(&mut chat, "call-a", "apply_patch", None);
    transcript(&events, &mut entries);
    assert_eq!(entries.len(), 2);
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("Editing files"), "{text}");
    assert!(!text.contains("Previewing"), "{text}");
}

/// A server that names the call only in its done event sent the frames
/// before that under no id: the done frame with the call's id belongs to
/// the same preview's entry, which the call then takes over; no unnamed
/// `Previewing` entry is left beside it.
#[test]
fn a_preview_sent_under_no_id_is_the_entry_the_call_takes_over() {
    let (mut chat, events) = chat_in(false);
    let mut entries = Vec::new();
    chat.handle_turn_update(TurnUpdate::Started);
    transcript(&events, &mut entries);
    entries.clear();

    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: String::new(),
        preview: patch_preview(vec![patch_file("update", "src/lib.rs", None, "+new")]),
    });
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 1);
    let preview_entry = entries[0].clone();

    // The done frame, under the call's id, replaces the same entry.
    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: "call-named".to_string(),
        preview: patch_preview(vec![patch_file(
            "update",
            "src/lib.rs",
            None,
            "@@ 1 1\n+new\n+another",
        )]),
    });
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 1, "the done frame is that preview's");
    assert!(Arc::ptr_eq(&entries[0], &preview_entry));
    assert!(cell_text(entries[0].as_ref()).contains("+another"));

    tool_started(&mut chat, "call-named", "apply_patch", Some("src/lib.rs"));
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 1);
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("Editing files"), "{text}");
    assert!(!text.contains("Previewing"), "{text}");
}

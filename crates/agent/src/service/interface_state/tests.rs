use std::fs;
use std::path::Path;

use crate::AgentSessionId;
use serde_json::{json, Value};

use super::{record_selection, InterfaceStorage, StateFile, MAX_SEEN, TUI_STATE_FILE};
fn file(dir: &Path) -> Value {
    serde_json::from_slice(&fs::read(dir.join(TUI_STATE_FILE)).unwrap()).unwrap()
}

fn recovered(dir: &Path) -> Vec<String> {
    fs::read_dir(dir.join(".recovery"))
        .map(|entries| {
            entries
                .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
                .collect()
        })
        .unwrap_or_default()
}

fn id(value: u64) -> AgentSessionId {
    AgentSessionId::new(value)
}

#[test]
fn the_marks_are_written_and_read_back() {
    let home = tempfile::tempdir().unwrap();
    let (mut state, warning) = StateFile::load(home.path());
    assert_eq!(warning, None, "no file is no problem");
    state.agents.pinned.insert(id(3));
    state.agents.hidden.insert(id(7));
    state.agents.seen.insert(id(3), 1_700_000_000_000);
    state.save_now().unwrap();
    assert_eq!(
        file(home.path()),
        json!({ "mentionUsage": [], "commandUsage": [], "revision": 0, "agents": {
            "pinned": [3],
            "hidden": [7],
            "seen": { "3": 1_700_000_000_000_u64 },
        }})
    );
    let (again, warning) = StateFile::load(home.path());
    assert_eq!(warning, None);
    assert_eq!(again.agents, state.agents);
    assert!(again.agents.unread(id(3), 1_700_000_000_001));
    assert!(!again.agents.unread(id(3), 1_700_000_000_000));
    assert!(!again.agents.unread(id(4), 1), "a session never shown");
}

#[test]
fn unknown_keys_are_kept_as_they_were() {
    let home = tempfile::tempdir().unwrap();
    let original = json!({
        "later": { "a": 1 },
        "agents": { "pinned": [1], "sections": ["x"] },
    });
    fs::write(home.path().join(TUI_STATE_FILE), original.to_string()).unwrap();
    let (mut state, warning) = StateFile::load(home.path());
    assert_eq!(warning, None);
    state.agents.hidden.insert(id(2));
    state.save_now().unwrap();
    let written = file(home.path());
    assert_eq!(written["later"], json!({ "a": 1 }));
    assert_eq!(written["agents"]["sections"], json!(["x"]));
    assert_eq!(written["agents"]["hidden"], json!([2]));
    assert!(recovered(home.path()).is_empty(), "nothing was left out");
}

#[test]
fn an_entry_not_understood_is_left_out_and_the_file_moved_aside_before_a_write() {
    let home = tempfile::tempdir().unwrap();
    let original = json!({ "agents": {
        "pinned": [1, "two", 3],
        "hidden": "all",
        "seen": { "4": 10, "five": 11, "6": "soon" },
    }});
    fs::write(home.path().join(TUI_STATE_FILE), original.to_string()).unwrap();
    let (mut state, warning) = StateFile::load(home.path());
    assert_eq!(warning, None);
    assert_eq!(
        state.agents.pinned.iter().copied().collect::<Vec<_>>(),
        [id(1), id(3)]
    );
    assert!(state.agents.hidden.is_empty());
    assert_eq!(state.agents.seen.len(), 1);
    // Read alone, the file is left as it is.
    assert!(recovered(home.path()).is_empty());
    state.save_now().unwrap();
    let kept = recovered(home.path());
    assert_eq!(kept.len(), 1);
    assert_eq!(serde_json::from_str::<Value>(&kept[0]).unwrap(), original);
    assert_eq!(file(home.path())["agents"]["pinned"], json!([1, 3]));
}

#[test]
fn a_file_that_is_not_a_json_object_is_moved_aside_at_once() {
    let home = tempfile::tempdir().unwrap();
    fs::write(home.path().join(TUI_STATE_FILE), "[1, 2").unwrap();
    let (mut state, warning) = StateFile::load(home.path());
    assert!(warning.unwrap().contains("moved aside"));
    assert_eq!(recovered(home.path()), ["[1, 2"]);
    assert_eq!(state.agents, Default::default());
    state.save_now().unwrap();
}

#[test]
fn a_file_that_cannot_be_read_is_never_written_over() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir(home.path().join(TUI_STATE_FILE)).unwrap();
    let (mut state, warning) = StateFile::load(home.path());
    assert!(warning.unwrap().contains("was not read"));
    state.agents.pinned.insert(id(1));
    assert!(state.save_now().is_err());
    assert!(home.path().join(TUI_STATE_FILE).is_dir());
}

#[test]
fn only_the_latest_showings_are_kept() {
    let home = tempfile::tempdir().unwrap();
    let (mut state, _) = StateFile::load(home.path());
    let count = u64::try_from(MAX_SEEN).unwrap() + 10;
    for value in 0..count {
        state.agents.seen.insert(id(value), u128::from(value));
    }
    state.save_now().unwrap();
    let seen = &state.agents.seen;
    assert_eq!(seen.len(), MAX_SEEN);
    assert!(!seen.contains_key(&id(9)) && seen.contains_key(&id(10)));
}

#[test]
fn mention_frequency_history_retains_only_the_latest_fifty_confirmed_selections() {
    let home = tempfile::tempdir().unwrap();
    let (mut state, warning) = StateFile::load(home.path());
    assert!(warning.is_none());
    for index in 0..60 {
        record_selection(&mut state.mention_usage, format!("skill://system:{index}"));
        record_selection(&mut state.command_usage, format!("ext:{index}"));
    }
    state.save_now().unwrap();
    let (loaded, warning) = StateFile::load(home.path());
    assert!(warning.is_none());
    assert_eq!(loaded.mention_usage.len(), 50);
    assert_eq!(loaded.command_usage.len(), 50);
    assert_eq!(loaded.command_usage[0], "ext:10");
    assert_eq!(loaded.mention_usage.first().unwrap(), "skill://system:10");
    assert_eq!(loaded.mention_usage.last().unwrap(), "skill://system:59");
}

#[test]
fn invalid_usage_entries_are_quarantined_without_discarding_valid_entries() {
    let home = tempfile::tempdir().unwrap();
    fs::write(
        home.path().join(TUI_STATE_FILE),
        r#"{"mentionUsage":["mcp://files",null,42,"skill://system:test"],"commandUsage":[false,"model"],"future":true}"#,
    )
    .unwrap();
    let (mut state, _) = StateFile::load(home.path());
    assert_eq!(state.mention_usage, ["mcp://files", "skill://system:test"]);
    assert_eq!(state.command_usage, ["model"]);
    state.save_now().unwrap();
    assert_eq!(recovered(home.path()).len(), 1);
    assert_eq!(file(home.path())["future"], true);
}

#[test]
fn the_revision_rises_only_when_a_patch_changes_the_state() {
    let home = tempfile::tempdir().unwrap();
    let storage = InterfaceStorage::new(home.path().to_path_buf());
    assert_eq!(storage.state().revision, 0);
    assert_eq!(storage.revision(), 0);
    storage
        .patch(crate::AgentInterfacePatch {
            pinned: vec![(id(3), true)],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(storage.revision(), 1);
    // The same patch again changes nothing and does not raise it.
    storage
        .patch(crate::AgentInterfacePatch {
            pinned: vec![(id(3), true)],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(storage.revision(), 1);
    // The disk agrees with the memory snapshot.
    assert_eq!(file(home.path())["revision"], 1);
    let (again, warning) = StateFile::load(home.path());
    assert_eq!(warning, None);
    assert_eq!(again.revision, 1);
    storage
        .patch(crate::AgentInterfacePatch {
            mention: Some("skill://one".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(storage.revision(), 2);
    assert_eq!(file(home.path())["revision"], 2);
}

#[test]
fn an_unmanaged_revision_entry_is_quarantined_like_other_bad_entries() {
    let home = tempfile::tempdir().unwrap();
    fs::write(
        home.path().join(TUI_STATE_FILE),
        r#"{"revision":"soon","agents":{"pinned":[1]}}"#,
    )
    .unwrap();
    let storage = InterfaceStorage::new(home.path().to_path_buf());
    assert_eq!(storage.revision(), 0);
    storage
        .patch(crate::AgentInterfacePatch {
            pinned: vec![(id(1), false)],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(recovered(home.path()).len(), 1);
    assert_eq!(file(home.path())["revision"], 1);
}

/// Two Agents over the same data directory merge their patches one after
/// another, and the later one starts from what the earlier one wrote.
#[test]
fn concurrent_instances_sharing_a_data_directory_keep_each_others_patches() {
    use crate::AgentInterfacePatch;
    let home = tempfile::tempdir().unwrap();
    let agents: Vec<InterfaceStorage> = (0..4)
        .map(|_| InterfaceStorage::new(home.path().to_path_buf()))
        .collect();
    let start = std::sync::Arc::new(std::sync::Barrier::new(agents.len()));
    let threads: Vec<_> = agents
        .into_iter()
        .enumerate()
        .map(|(index, storage)| {
            let start = start.clone();
            std::thread::spawn(move || {
                start.wait();
                for round in 0..8u64 {
                    storage
                        .patch(AgentInterfacePatch {
                            pinned: vec![(id(index as u64 * 100 + round), true)],
                            hidden: vec![(id(1000 + index as u64), true)],
                            seen: vec![(id(index as u64), Some(u128::from(round + 1)))],
                            mention: Some(format!("skill://t{index}-{round}")),
                            command: Some(format!("cmd{index}")),
                        })
                        .unwrap();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let (state, warning) = StateFile::load(home.path());
    assert_eq!(warning, None);
    for index in 0..4u64 {
        assert!(state.agents.hidden.contains(&id(1000 + index)));
        assert_eq!(state.agents.seen[&id(index)], 8);
        for round in 0..8u64 {
            assert!(state.agents.pinned.contains(&id(index * 100 + round)));
        }
        assert!(state
            .mention_usage
            .iter()
            .any(|identity| identity == &format!("skill://t{index}-7")));
        assert!(state
            .command_usage
            .iter()
            .any(|name| name == &format!("cmd{index}")));
    }
    // Each changing patch rose the revision; nothing was lost.
    assert_eq!(state.revision, 4 * 8);
}

const CHILD_SCENARIO: &str = "HANAFUBUKI_INTERFACE_STATE_CHILD";

#[test]
fn child_scenario() {
    let Ok(spec) = std::env::var(CHILD_SCENARIO) else {
        return;
    };
    let (directory, index) = spec.split_once('|').unwrap();
    let index: u64 = index.parse().unwrap();
    let storage = InterfaceStorage::new(Path::new(directory).to_path_buf());
    for round in 0..10u64 {
        storage
            .patch(crate::AgentInterfacePatch {
                pinned: vec![(id(index * 1000 + round), true)],
                hidden: vec![(id(2000 + index), true)],
                seen: vec![(id(index), Some(u128::from(round + 1)))],
                mention: Some(format!("skill://process-{index}-{round}")),
                command: Some(format!("process-{index}")),
            })
            .unwrap();
    }
}

#[test]
fn separate_processes_patching_the_same_state_file_lose_no_updates() {
    let home = tempfile::tempdir().unwrap();
    let mut children = Vec::new();
    for index in 0..3u64 {
        let spec = format!("{}|{index}", home.path().display());
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "service::interface_state::tests::child_scenario",
                "--exact",
                "--nocapture",
            ])
            .env(CHILD_SCENARIO, spec)
            .spawn()
            .unwrap();
        children.push(child);
    }
    let parent = InterfaceStorage::new(home.path().to_path_buf());
    for round in 0..10u64 {
        parent
            .patch(crate::AgentInterfacePatch {
                pinned: vec![(id(3000 + round), true)],
                hidden: vec![(id(2003), true)],
                seen: vec![(id(3), Some(u128::from(round + 1)))],
                mention: Some(format!("skill://process-3-{round}")),
                command: Some("process-3".into()),
            })
            .unwrap();
    }
    for mut child in children {
        assert!(
            child.wait().unwrap().success(),
            "a child process sharing the data directory failed"
        );
    }
    let (state, warning) = StateFile::load(home.path());
    assert_eq!(warning, None);
    for index in 0..4u64 {
        assert!(state.agents.hidden.contains(&id(2000 + index)));
        assert_eq!(state.agents.seen[&id(index)], 10);
        assert!(state
            .command_usage
            .iter()
            .any(|name| name == &format!("process-{index}")));
        for round in 0..10u64 {
            assert!(state.agents.pinned.contains(&id(index * 1000 + round)));
        }
    }
    assert_eq!(state.revision, 4 * 10);
}

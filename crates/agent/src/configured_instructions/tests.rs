use super::*;

fn with_file(workspace: &Path, name: &str, content: &str) {
    std::fs::write(workspace.join(name), content).expect("the fixture file is written");
}

fn workspace() -> tempfile::TempDir {
    tempfile::tempdir().expect("a temporary workspace")
}

/// The file's text replaces the inline one, and wins over it.
#[test]
fn the_file_wins_over_the_text() {
    let root = workspace();
    with_file(root.path(), "own.md", "from the file");
    let resolved = resolve_configured_instructions(
        &AgentConfiguredInstructions {
            text: Some("from the text".to_string()),
            file: Some("own.md".to_string()),
        },
        root.path(),
    );
    assert_eq!(resolved.text.as_deref(), Some("from the file"));
    assert!(resolved.warnings.is_empty());
}

/// A relative path resolves against the workspace, as other path-like keys
/// do; an absolute one is used as it is.
#[test]
fn a_relative_path_resolves_against_the_workspace() {
    let root = workspace();
    let nested = root.path().join("nested");
    std::fs::create_dir_all(&nested).expect("the directory is made");
    with_file(&nested, "own.md", "nested text");
    let resolved = resolve_configured_instructions(
        &AgentConfiguredInstructions {
            text: None,
            file: Some("nested/own.md".to_string()),
        },
        root.path(),
    );
    assert_eq!(resolved.text.as_deref(), Some("nested text"));
}

/// A file that is not there falls back to the text and says why.
#[test]
fn a_missing_file_falls_back_to_the_text() {
    let root = workspace();
    let resolved = resolve_configured_instructions(
        &AgentConfiguredInstructions {
            text: Some("from the text".to_string()),
            file: Some("absent.md".to_string()),
        },
        root.path(),
    );
    assert_eq!(resolved.text.as_deref(), Some("from the text"));
    assert_eq!(resolved.warnings.len(), 1);
    assert!(resolved.warnings[0].contains("could not be read"));
}

/// An empty file is no instruction at all, not an empty system prompt.
#[test]
fn an_empty_file_falls_back_rather_than_emptying_the_instructions() {
    let root = workspace();
    with_file(root.path(), "blank.md", "   \n\n\t");
    let resolved = resolve_configured_instructions(
        &AgentConfiguredInstructions {
            text: None,
            file: Some("blank.md".to_string()),
        },
        root.path(),
    );
    assert_eq!(resolved.text, None, "the Agent's own instructions apply");
    assert_eq!(resolved.warnings.len(), 1);
    assert!(resolved.warnings[0].contains("is empty"));
}

/// Neither key set is nothing configured, without a warning.
#[test]
fn nothing_configured_resolves_to_nothing() {
    let root = workspace();
    let resolved =
        resolve_configured_instructions(&AgentConfiguredInstructions::default(), root.path());
    assert_eq!(resolved.text, None);
    assert!(resolved.warnings.is_empty());
}

#[test]
fn an_absolute_compaction_prompt_file_needs_no_inline_text_or_workspace() {
    let root = workspace();
    with_file(root.path(), "summary.md", "Keep decisions.\nKeep tests.\n");
    let settings = hanafubuki_agent_config::AgentCompactionSettings {
        prompt_file: Some(root.path().join("summary.md").to_str().unwrap().to_owned()),
        ..Default::default()
    };
    let prompt = compaction_prompt(&settings, || panic!("an absolute path needs no workspace"));
    assert_eq!(prompt.as_deref(), Some("Keep decisions.\nKeep tests."));
}

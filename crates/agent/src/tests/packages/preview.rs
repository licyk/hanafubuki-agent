use super::*;

#[test]
fn a_review_lists_content_without_installing_or_executing_the_package() {
    let paths = test_paths("package-preview");
    let root = claude_plugin(
        &paths,
        "showcase",
        json!({
            "test-stdio": {"command":"never-start","args":[]},
            "test-http": {"url":"http://127.0.0.1:1234/mcp"}
        }),
        Some(json!({"Stop":[{"hooks":[{"type":"command","command":"never-run"}]}]})),
    );
    write(
        &root.join("agents/reviewer.md"),
        "---\ndescription: A reviewer.\n---\nCheck the plan.\n",
    );
    let preview = preview_package(&root, "owner").unwrap();
    assert!(
        preview.validation.issues.is_empty(),
        "{:?}",
        preview.validation.issues
    );
    assert_eq!(preview.id, "showcase@owner");
    assert_eq!(preview.roles, ["showcase:reviewer"]);
    assert_eq!(preview.skills, ["showcase:search"]);
    assert_eq!(preview.hooks.len(), 1);
    assert_eq!(preview.hooks[0].trust, HookTrust::Untrusted);
    assert_eq!(preview.hooks[0].event, HookEventName::Stop);
    assert_eq!(preview.mcp_servers.len(), 2);
    assert!(!paths.app_data_dir.join("plugins").exists());
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

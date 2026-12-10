use super::*;
use hanafubuki_agent_foundation::file_links::FileLocation;
#[test]
fn file_links_follow_workspace_paths_and_locations() {
    let root = std::env::temp_dir();
    let item = ConversationItem::UserMessage {
        images: vec![],
        text: "[doc](notes.md:8:2) [same](notes.md) [web](https://example.org/x) `src/other.rs`"
            .into(),
    };
    let entries = references(item, &root);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].path, root.join("notes.md"));
    assert_eq!(
        entries[0].location,
        Some(FileLocation {
            line: 8,
            column: Some(2)
        })
    );
    assert_eq!(
        entries[1].label,
        Path::new("src").join("other.rs").to_string_lossy()
    );
}

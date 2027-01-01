use hanafubuki_agent_contracts::extensions::{
    StatusTone, StatusWidget, StatusWidgetRegistry, ToolDisplayHint, ViewBlock,
};
use hanafubuki_agent_contracts::{AgentToolDisplay, AgentToolDisplayMetadata};
use hanafubuki_agent_tool_contracts::ToolOutput;

#[test]
fn status_widget_registry_upserts_deduplicates_and_clears_by_owner() {
    let registry = StatusWidgetRegistry::default();
    let rx = registry.subscribe();
    assert_eq!(*rx.borrow(), 0);

    let widget = StatusWidget {
        owner: "git@local".into(),
        id: "branch".into(),
        label: Some("Git".into()),
        text: " main ".into(),
        tone: Some(StatusTone::Success),
        tooltip: None,
    };
    registry.upsert(widget.clone());
    assert_eq!(*rx.borrow(), 1);
    let catalog = registry.catalog();
    assert_eq!(catalog.revision, 1);
    assert_eq!(catalog.widgets.len(), 1);
    assert_eq!(catalog.widgets[0].text, "main");

    // Re-upserting identical widget does not bump revision.
    registry.upsert(widget);
    assert_eq!(*rx.borrow(), 1);

    registry.upsert(StatusWidget {
        owner: "other@local".into(),
        id: "sync".into(),
        label: None,
        text: "ok".into(),
        tone: None,
        tooltip: None,
    });
    assert_eq!(registry.catalog().widgets.len(), 2);

    registry.clear_owner("git@local");
    let after = registry.catalog();
    assert_eq!(after.widgets.len(), 1);
    assert_eq!(after.widgets[0].owner, "other@local");

    registry.remove("other@local", "sync");
    assert!(registry.catalog().widgets.is_empty());
}

#[test]
fn tool_display_metadata_extension_hint_overrides_fallback_display() {
    let output = ToolOutput::structured(serde_json::json!({ "count": 3 }), false);
    let metadata = AgentToolDisplayMetadata {
        extension_display: Some(ToolDisplayHint {
            summary: Some("Found 3 matches".into()),
            group: None,
            blocks: vec![ViewBlock::Markdown {
                text: "**3** matches".into(),
            }],
        }),
        ..Default::default()
    };
    assert!(!metadata.is_empty());
    let shown = AgentToolDisplay::fallback(&output).with_metadata(&metadata);
    assert_eq!(
        shown,
        AgentToolDisplay::Extension {
            summary: Some("Found 3 matches".into()),
            blocks: vec![ViewBlock::Markdown {
                text: "**3** matches".into(),
            }],
        }
    );
}

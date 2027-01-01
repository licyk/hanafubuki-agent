use hanafubuki_agent_extension_types::{
    ActionContinuation, ActionOutcome, BadgeItem, ContributionSnapshot, DynamicToolEffect,
    DynamicToolExecution, DynamicToolRisk, ExtensionReport, FormField, FormFieldKind, NotifyLevel,
    ReportPage, ReportRow, SelectOption, StatusTone, StatusWidget, StatusWidgetCatalog,
    ToolDisplayHint, ToolGroupHint, ViewBlock, ViewPage,
};
use serde_json::json;

#[test]
fn legacy_report_decodes_as_view_outcome_and_round_trips() {
    let legacy = json!({
        "title": "Workspace summary",
        "pages": [{
            "title": "/repo",
            "rows": [{ "label": "file", "text": "README.md" }]
        }]
    });
    let outcome = ActionOutcome::from_wire(legacy).expect("legacy report should decode");
    assert_eq!(
        outcome,
        ActionOutcome::View {
            title: "Workspace summary".into(),
            pages: vec![ViewPage {
                title: "/repo".into(),
                blocks: vec![ViewBlock::Fields {
                    rows: vec![ReportRow {
                        label: Some("file".into()),
                        text: "README.md".into(),
                    }]
                }]
            }]
        }
    );
    let fallback = outcome.to_report_fallback();
    assert_eq!(
        fallback,
        ExtensionReport {
            title: "Workspace summary".into(),
            pages: vec![ReportPage {
                title: "/repo".into(),
                rows: vec![ReportRow {
                    label: Some("file".into()),
                    text: "README.md".into(),
                }]
            }]
        }
    );
}

#[test]
fn v2_outcomes_and_unknown_variants_decode_tolerantly() {
    let select = ActionOutcome::Select {
        title: "Choose session".into(),
        placeholder: Some("Filter...".into()),
        items: vec![SelectOption {
            label: "Session 1".into(),
            value: "1".into(),
            description: Some("Active".into()),
        }],
        continuation_token: "step-2".into(),
    };
    let wire = serde_json::to_value(&select).unwrap();
    assert_eq!(ActionOutcome::from_wire(wire).unwrap(), select);

    let form = ActionOutcome::Form {
        title: "Configure".into(),
        fields: vec![FormField {
            id: "branch".into(),
            label: "Branch".into(),
            kind: FormFieldKind::Text,
            required: true,
            placeholder: Some("main".into()),
            default_value: Some(json!("main")),
            options: Vec::new(),
        }],
        submit_label: Some("Run".into()),
        continuation_token: "form-1".into(),
    };
    let wire = serde_json::to_value(&form).unwrap();
    assert_eq!(ActionOutcome::from_wire(wire).unwrap(), form);

    let notify = ActionOutcome::Notify {
        level: NotifyLevel::Warning,
        message: "Stale cache".into(),
    };
    let wire = serde_json::to_value(&notify).unwrap();
    assert_eq!(ActionOutcome::from_wire(wire).unwrap(), notify);

    let future_outcome = json!({ "kind": "futureWidget", "extra": 42 });
    assert_eq!(
        ActionOutcome::from_wire(future_outcome).unwrap(),
        ActionOutcome::Unknown
    );
}

#[test]
fn status_widgets_display_hints_and_contributions_decode_tolerantly() {
    let catalog: StatusWidgetCatalog = serde_json::from_value(json!({
        "revision": 3,
        "widgets": [{
            "owner": "git@local",
            "id": "branch",
            "label": "Git",
            "text": "main",
            "tone": "success",
            "unknownField": true
        }]
    }))
    .unwrap();
    assert_eq!(catalog.revision, 3);
    assert_eq!(
        catalog.widgets,
        vec![StatusWidget {
            owner: "git@local".into(),
            id: "branch".into(),
            label: Some("Git".into()),
            text: "main".into(),
            tone: Some(StatusTone::Success),
            tooltip: None,
        }]
    );

    let display: ToolDisplayHint = serde_json::from_value(json!({
        "summary": "Found 2 items",
        "group": "exploration",
        "blocks": [
            { "type": "badges", "items": [{ "label": "ok", "tone": "accent" }] },
            { "type": "futureBlock", "payload": 123 }
        ]
    }))
    .unwrap();
    assert_eq!(display.group, Some(ToolGroupHint::Exploration));
    assert_eq!(
        display.blocks,
        vec![
            ViewBlock::Badges {
                items: vec![BadgeItem {
                    label: "ok".into(),
                    tone: Some(StatusTone::Accent),
                }]
            },
            ViewBlock::Unknown,
        ]
    );

    let snapshot: ContributionSnapshot = serde_json::from_value(json!({
        "tools": [{
            "name": "diff_summary",
            "description": "Summarize git diff",
            "effect": "readOnly",
            "executionClass": "concurrentRead",
            "riskClass": "low"
        }],
        "hooks": { "approval": true }
    }))
    .unwrap();
    assert_eq!(snapshot.tools.len(), 1);
    assert_eq!(snapshot.tools[0].effect, DynamicToolEffect::ReadOnly);
    assert_eq!(
        snapshot.tools[0].execution_class,
        DynamicToolExecution::ConcurrentRead
    );
    assert_eq!(snapshot.tools[0].risk_class, DynamicToolRisk::Low);
    assert!(snapshot.hooks.approval);

    let cont = ActionContinuation {
        continuation_token: "tok".into(),
        selection: Some("a".into()),
        ..Default::default()
    };
    let round: ActionContinuation =
        serde_json::from_value(serde_json::to_value(&cont).unwrap()).unwrap();
    assert_eq!(round, cont);
}

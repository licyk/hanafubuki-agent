//! The model policy record and its capability-aware fields.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn the_model_policy_is_one_record() {
    let (service, paths, config) = service_with_config("settings-catalog-policy", with_token);
    {
        let catalog = service.settings_catalog().await.unwrap();
        let fields = &collection(&catalog, "modelPolicy").record;
        for key in ["contextWindowTokens", "autoCompactThresholdPercent"] {
            assert_eq!(
                fields.iter().find(|spec| spec.key == key).unwrap().default,
                Some(SettingValue::Null),
                "{key}"
            );
        }
    }
    service
        .run_settings_action(action(
            "modelPolicy",
            Some("policy"),
            "save",
            Some(2),
            json!({"model": "other-model", "contextWindowTokens": 4096}),
        ))
        .await
        .unwrap();
    let policy = config.providers().unwrap().model_policy;
    assert_eq!(policy.model, "other-model");
    assert_eq!(policy.context_window_tokens, Some(4096));
    service
        .run_settings_action(action(
            "modelPolicy",
            Some("policy"),
            "save",
            Some(3),
            json!({"contextWindowTokens": null}),
        ))
        .await
        .unwrap();
    assert_eq!(
        config
            .providers()
            .unwrap()
            .model_policy
            .context_window_tokens,
        None
    );
    let refused = service
        .run_settings_action(action(
            "modelPolicy",
            Some("policy"),
            "save",
            Some(4),
            json!({"autoCompactThresholdPercent": 0}),
        ))
        .await
        .unwrap_err();
    assert!(refused.contains("autoCompactThresholdPercent"), "{refused}");

    let catalog = service.settings_catalog().await.unwrap();
    let record = &collection(&catalog, "modelPolicy").records[0];
    assert_eq!(
        record.values["customTurnBudget"],
        SettingValue::Boolean(false)
    );
    assert_eq!(
        record.values.get("turnBudget.maximumToolInvocations"),
        None,
        "no cumulative tool-call limit by default"
    );
    service
        .run_settings_action(action(
            "modelPolicy",
            Some("policy"),
            "save",
            Some(4),
            json!({"customTurnBudget": true, "turnBudget.maximumToolInvocations": 32_000}),
        ))
        .await
        .unwrap();
    let budget = config
        .providers()
        .unwrap()
        .model_policy
        .turn_budget
        .unwrap();
    assert_eq!(budget.maximum_tool_invocations, Some(32_000));
    assert_eq!(budget.maximum_in_flight_tools, 8);
    service
        .run_settings_action(action(
            "modelPolicy",
            Some("policy"),
            "save",
            Some(5),
            json!({"turnBudget.maximumToolInvocations": null}),
        ))
        .await
        .unwrap();
    assert_eq!(
        config
            .providers()
            .unwrap()
            .model_policy
            .turn_budget
            .unwrap()
            .maximum_tool_invocations,
        None
    );
    service
        .run_settings_action(action(
            "modelPolicy",
            Some("policy"),
            "save",
            Some(6),
            json!({"customTurnBudget": false}),
        ))
        .await
        .unwrap();
    assert_eq!(config.providers().unwrap().model_policy.turn_budget, None);
    for (threshold, expected) in [(json!(85), Some(85)), (json!(null), None)] {
        let revision = config.providers().unwrap().revision;
        service
            .run_settings_action(action(
                "modelPolicy",
                Some("policy"),
                "save",
                Some(revision),
                json!({"autoCompactThresholdPercent": threshold}),
            ))
            .await
            .unwrap();
        assert_eq!(
            config
                .providers()
                .unwrap()
                .model_policy
                .auto_compact_threshold_percent,
            expected
        );
    }
    done(service, paths);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_policys_effort_offers_the_models_known_levels_and_takes_a_typed_one() {
    let (service, paths, config) = service_with_config("settings-catalog-effort", with_token);
    let effort_kind = |catalog: &SettingsCatalog| {
        collection(catalog, "modelPolicy")
            .record
            .iter()
            .find(|spec| spec.key == "reasoningEffort")
            .unwrap()
            .kind
            .clone()
    };
    let offered = |values: Vec<SettingChoice>| SettingKind::ChoiceOrText {
        values,
        maximum_chars: Some(64),
        nullable: true,
    };
    let catalog = service.settings_catalog().await.unwrap();
    assert_eq!(effort_kind(&catalog), offered(Vec::new()), "no level known");

    config
        .mutate_providers(2, |registry| {
            registry.providers[0].models.insert(
                "fixture-model".into(),
                AgentModelOverrideSettings {
                    reasoning_efforts: Some(vec![
                        ModelReasoningEffort::Low,
                        ModelReasoningEffort::High,
                    ]),
                    ..AgentModelOverrideSettings::default()
                },
            );
            Ok(())
        })
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    assert_eq!(
        effort_kind(&catalog),
        offered(vec![
            SettingChoice::new("low", "low"),
            SettingChoice::new("high", "high"),
        ])
    );

    let revision = |config: &AgentConfig| config.providers().unwrap().revision;
    let save = |effort: serde_json::Value| {
        action(
            "modelPolicy",
            Some("policy"),
            "save",
            Some(revision(&config)),
            json!({ "reasoningEffort": effort }),
        )
    };
    service
        .run_settings_action(save(json!("max")))
        .await
        .unwrap();
    assert_eq!(
        config.providers().unwrap().model_policy.reasoning_effort,
        Some(ModelReasoningEffort::parse("max").unwrap())
    );
    let catalog = service.settings_catalog().await.unwrap();
    assert_eq!(
        collection(&catalog, "modelPolicy").records[0].values["reasoningEffort"],
        SettingValue::Text("max".into())
    );
    service
        .run_settings_action(save(json!("none")))
        .await
        .unwrap();
    assert_eq!(
        config.providers().unwrap().model_policy.reasoning_effort,
        Some(ModelReasoningEffort::parse("none").unwrap())
    );
    service
        .run_settings_action(save(json!(null)))
        .await
        .unwrap();
    assert_eq!(
        config.providers().unwrap().model_policy.reasoning_effort,
        None
    );
    for effort in [Some(ModelReasoningEffort::High), None] {
        service
            .run_settings_action(action(
                "modelPolicy",
                Some("policy"),
                "save",
                Some(revision(&config)),
                json!({"planReasoningEffort":effort}),
            ))
            .await
            .unwrap();
        let policy = config.providers().unwrap().model_policy;
        assert_eq!(policy.plan_reasoning_effort, effort);
        assert_eq!(policy.reasoning_effort, None);
    }
    done(service, paths);
}

/// The policy's window, unset, names the model's window with its source in
/// the words `/status` and `doctor` use (`built-in`, not `built_in`), and
/// the exact number a person would type.
#[tokio::test(flavor = "multi_thread")]
async fn the_policys_unset_window_names_the_models_window_and_its_source() {
    let (service, paths, config) = service_with_config("settings-catalog-window", with_token);
    config
        .mutate_providers(2, |registry| {
            registry.model_policy.model = "gpt-5.1".into();
            Ok(())
        })
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    let window = collection(&catalog, "modelPolicy")
        .record
        .iter()
        .find(|spec| spec.key == "contextWindowTokens")
        .unwrap();
    assert_eq!(window.summary, "Unset, the model's: 272000 (built-in)");
    done(service, paths);
}

#[test]
fn the_effort_choices_mark_the_models_default_and_are_none_without_levels() {
    let known = KnownReasoning::Levels {
        efforts: vec![ModelReasoningEffort::Low, ModelReasoningEffort::Medium],
        default: Some(ModelReasoningEffort::Medium),
    };
    assert_eq!(
        crate::reasoning_effort_choices(&known),
        [
            SettingChoice::new("low", "low"),
            SettingChoice::new("medium", "medium (model default)"),
        ]
    );
    for known in [
        KnownReasoning::Unknown,
        KnownReasoning::Unsupported { learned: true },
    ] {
        assert!(crate::reasoning_effort_choices(&known).is_empty());
    }
}

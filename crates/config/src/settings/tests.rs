use super::*;
use crate::sections::LayerRead;
use crate::{SettingKind, SettingValue};

fn patch(value: serde_json::Value) -> Result<AgentSettingsPatch, serde_json::Error> {
    serde_json::from_value(value)
}

#[test]
fn a_patch_replaces_only_what_it_names() {
    let mut settings = AgentSettings {
        searxng_base_url: Some("https://search.example.test".into()),
        ..AgentSettings::default()
    };
    patch(serde_json::json!({
        "permissionMode": "full_access",
        "webFetchUseJinaReader": true,
        "webFetchResolveThroughProxy": true
    }))
    .unwrap()
    .apply(&mut settings)
    .unwrap();
    assert_eq!(settings.permission_mode, AgentPermissionMode::FullAccess);
    assert!(settings.web_fetch_use_jina_reader);
    assert!(settings.web_fetch_resolve_through_proxy);
    assert_eq!(
        settings.searxng_base_url.as_deref(),
        Some("https://search.example.test")
    );

    patch(serde_json::json!({"searxngBaseUrl": null}))
        .unwrap()
        .apply(&mut settings)
        .unwrap();
    assert_eq!(settings.searxng_base_url, None);
}

#[test]
fn a_patch_is_checked_as_a_whole() {
    let mut settings = AgentSettings::default();
    let error = patch(serde_json::json!({"webSearchProvider": "searxng"}))
        .unwrap()
        .apply(&mut settings.clone())
        .unwrap_err();
    assert!(error.contains("searxngBaseUrl is required"));
    for url in [
        "   ",
        "https://user:secret@search.example.test",
        "not a url",
    ] {
        assert!(patch(serde_json::json!({"searxngBaseUrl": url}))
            .unwrap()
            .apply(&mut settings)
            .is_err());
    }
    let memory = AgentMemorySettings {
        max_sessions_per_pass: 0,
        ..AgentMemorySettings::default()
    };
    assert!(AgentSettingsPatch {
        memory: Some(memory),
        ..AgentSettingsPatch::default()
    }
    .apply(&mut settings)
    .is_err());
    assert_eq!(settings, AgentSettings::default());
}

#[test]
fn a_patch_refuses_a_key_it_does_not_know() {
    assert!(patch(serde_json::json!({"disabledPlugins": ["titles"]})).is_err());
    assert!(patch(serde_json::json!({"agentPermissionMode": "manual"})).is_err());
}

#[test]
fn compaction_fields_fall_back_one_by_one() {
    let object = serde_json::json!({
        "compaction": {
            "strategy": "hierarchical",
            "background": {"thresholdPercent": 0, "childSessions": false},
            "hierarchical": {
                "maxContextLimitPercent": 70,
                "emergencyThresholdPercent": 101,
                "minSummaryLength": 30000,
                "maxSummaryLength": 40000,
                "protectedTools": ["shell"],
                "absorb": true,
                "unknown": 1
            }
        }
    });
    let mut read = LayerRead::default();
    let settings = decode_settings(
        object.as_object().unwrap(),
        &AgentSettings::default(),
        "config.toml",
        &mut read,
    );
    let repairs = read.repairs;
    let compaction = settings.compaction;
    assert_eq!(compaction.strategy, AgentCompactionStrategy::Hierarchical);
    assert_eq!(compaction.background.threshold_percent, 65);
    assert!(!compaction.background.child_sessions);
    let hierarchical = compaction.hierarchical;
    assert_eq!(hierarchical.max_context_limit_percent, 70);
    assert_eq!(hierarchical.emergency_threshold_percent, 95);
    // Read in either order, a pair that holds is kept.
    assert_eq!(hierarchical.min_summary_length, 30000);
    assert_eq!(hierarchical.max_summary_length, 40000);
    assert_eq!(hierarchical.protected_tools, vec!["shell".to_string()]);
    assert!(hierarchical.absorb);
    assert_eq!(
        repairs,
        vec![
            "compaction.background.thresholdPercent: the value is invalid and was replaced with its default",
            "compaction.hierarchical.emergencyThresholdPercent: the value is invalid and was replaced with its default",
        ]
    );

    let object = serde_json::json!({
        "compaction": {
            "strategy": "eventually",
            "hierarchical": {"minSummaryLength": 500, "maxSummaryLength": 100}
        }
    });
    let mut read = LayerRead::default();
    let settings = decode_settings(
        object.as_object().unwrap(),
        &AgentSettings::default(),
        "config.toml",
        &mut read,
    );
    let repairs = read.repairs;
    assert_eq!(settings.compaction, AgentCompactionSettings::default());
    assert_eq!(repairs.len(), 2, "{repairs:?}");
    assert!(repairs[1].contains("minSummaryLength is above maxSummaryLength"));
}

#[test]
fn a_compaction_patch_replaces_the_table_once_it_holds() {
    let mut settings = AgentSettings::default();
    patch(serde_json::json!({"compaction": {
        "strategy": "background",
        "background": {"thresholdPercent": 50, "childSessions": false},
        "hierarchical": AgentHierarchicalCompactionSettings::default()
    }}))
    .unwrap()
    .apply(&mut settings)
    .unwrap();
    assert_eq!(
        settings.compaction.strategy,
        AgentCompactionStrategy::Background
    );
    assert_eq!(settings.compaction.background.threshold_percent, 50);

    let mut crossed = AgentCompactionSettings::default();
    crossed.hierarchical.min_summary_length = 1_000_000;
    assert!(AgentSettingsPatch {
        compaction: Some(crossed),
        ..AgentSettingsPatch::default()
    }
    .apply(&mut settings)
    .is_err());
    assert!(
        patch(serde_json::json!({"compaction": {"strategy": "standard", "extra": 1}})).is_err()
    );
}

#[test]
fn compaction_threshold_and_window_default_to_none_and_fall_back_alone() {
    let defaults = AgentSettings::default().compaction;
    assert_eq!(defaults.threshold_percent, None);
    assert_eq!(defaults.context_window_tokens, None);

    let below = AgentCompactionSettings {
        threshold_percent: Some(75),
        context_window_tokens: Some(128_000),
        ..AgentCompactionSettings::default()
    };
    let below_settings = AgentSettings {
        compaction: below,
        ..AgentSettings::default()
    };
    let object = serde_json::json!({
        "compaction": { "thresholdPercent": 70, "contextWindowTokens": 200_000 }
    });
    let mut read = LayerRead::default();
    let settings = decode_settings(
        object.as_object().unwrap(),
        &below_settings,
        "config.toml",
        &mut read,
    );
    assert_eq!(settings.compaction.threshold_percent, Some(70));
    assert_eq!(settings.compaction.context_window_tokens, Some(200_000));
    assert!(read.repairs.is_empty(), "{:?}", read.repairs);

    for bad in [
        serde_json::json!({"thresholdPercent": 0}),
        serde_json::json!({"thresholdPercent": 101}),
        serde_json::json!({"contextWindowTokens": 0}),
    ] {
        let mut read = LayerRead::default();
        let doc = serde_json::json!({"compaction": bad})
            .as_object()
            .unwrap()
            .clone();
        let settings = decode_settings(&doc, &below_settings, "config.toml", &mut read);
        assert_eq!(settings.compaction.threshold_percent, Some(75), "{bad}");
        assert_eq!(
            settings.compaction.context_window_tokens,
            Some(128_000),
            "{bad}"
        );
        assert_eq!(read.repairs.len(), 1, "{bad}: {:?}", read.repairs);
    }

    let section = super::compaction::section();
    let threshold = section
        .settings
        .iter()
        .find(|spec| spec.key == "compaction.thresholdPercent")
        .unwrap();
    assert_eq!(threshold.default, Some(SettingValue::Null));
    let window = section
        .settings
        .iter()
        .find(|spec| spec.key == "compaction.contextWindowTokens")
        .unwrap();
    assert_eq!(window.default, Some(SettingValue::Null));
    assert_eq!(
        window.kind,
        SettingKind::Integer {
            minimum: Some(1),
            maximum: None
        }
    );

    for (strategy, visible) in [
        ("standard", true),
        ("background", true),
        ("hierarchical", false),
    ] {
        let values = std::collections::BTreeMap::from([(
            "compaction.strategy".to_string(),
            SettingValue::Text(strategy.into()),
        )]);
        assert_eq!(
            threshold.visible_in(&section.settings, |gate| {
                values.get(&gate.key).is_some_and(|v| gate.matches(v))
            }),
            visible,
            "{strategy}"
        );
    }
}

#[test]
fn model_policy_threshold_is_optional_and_bounded_when_set() {
    let mut policy = hanafubuki_agent_settings_types::AgentModelPolicySettings::default();
    assert_eq!(policy.auto_compact_threshold_percent, None);
    assert!(crate::validate_agent_model_policy(&policy).is_ok());
    for percent in [Some(1), Some(100), None] {
        policy.auto_compact_threshold_percent = percent;
        assert!(crate::validate_agent_model_policy(&policy).is_ok());
    }
    for percent in [Some(0), Some(101)] {
        policy.auto_compact_threshold_percent = percent;
        assert!(crate::validate_agent_model_policy(&policy).is_err());
    }
}

#[test]
fn an_app_server_reads_remote_listeners_and_a_token() {
    let object = serde_json::json!({
        "appServer": {
            "remoteListen": ["100.64.0.7:8788", "127.0.0.1:8789"],
            "remoteToken": "shh"
        }
    });
    let mut read = LayerRead::default();
    let settings = decode_settings(
        object.as_object().unwrap(),
        &AgentSettings::default(),
        "config.toml",
        &mut read,
    );
    assert!(read.repairs.is_empty(), "{:?}", read.repairs);
    assert_eq!(
        settings.app_server.remote_listen,
        vec!["100.64.0.7:8788".to_string(), "127.0.0.1:8789".to_string()]
    );
    assert_eq!(settings.app_server.remote_token.as_deref(), Some("shh"));

    // Absent fields keep the default: no listener, no token.
    let mut read = LayerRead::default();
    let settings = decode_settings(
        serde_json::json!({"appServer": {"idleExitMinutes": 5}})
            .as_object()
            .unwrap(),
        &AgentSettings::default(),
        "config.toml",
        &mut read,
    );
    assert!(settings.app_server.remote_listen.is_empty());
    assert_eq!(settings.app_server.remote_token, None);
}

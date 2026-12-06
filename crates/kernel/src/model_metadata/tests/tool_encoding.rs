//! The tool kinds a route's refusals taught it: the function tools alone,
//! per route, saved, kept for a week and forgotten with the other learned
//! facts.

use hanafubuki_agent_model_api::{ModelToolEncoding, ToolProviderCapabilities};

use super::*;

const PROVIDER: &str = "https://gateway.test/v1";

#[test]
fn a_refused_tool_kind_is_learned_per_route_and_expires_after_a_week() {
    let registry = registry();
    let model = route(PROVIDER, "model");
    assert_eq!(registry.tool_encoding(&model, NOW), None);

    registry.learn_function_tools_only(&model, NOW);
    assert_eq!(
        registry.tool_encoding(&model, NOW + 1),
        Some(ModelToolEncoding::Functions)
    );
    let resolved = registry.resolve(
        Some(&model),
        model.model(),
        ConfiguredModelFacts::default(),
        NOW + 1,
    );
    assert_eq!(
        resolved.tool_encoding,
        Some(Sourced {
            value: ModelToolEncoding::Functions,
            source: ModelMetadataSource::Learned,
            observed_at_ms: NOW,
        })
    );
    assert_eq!(
        registry.tool_encoding(&route(PROVIDER, "other"), NOW + 1),
        None,
        "per route"
    );
    assert_eq!(
        registry.tool_encoding(&model, NOW + LEARNED_TTL_MS),
        Some(ModelToolEncoding::Functions),
        "the fact holds for a week, its last millisecond included"
    );
    assert_eq!(
        registry.tool_encoding(&model, NOW + LEARNED_TTL_MS + 1),
        None,
        "a Provider that fixed its gateway is tried again"
    );
}

#[test]
fn what_the_person_configured_beats_the_learned_fact() {
    let registry = registry();
    let model = route(PROVIDER, "model");
    registry.learn_function_tools_only(&model, NOW);
    let resolved = registry.resolve(
        Some(&model),
        model.model(),
        ConfiguredModelFacts {
            tool_encoding: Some(ModelToolEncoding::Native),
            ..ConfiguredModelFacts::default()
        },
        NOW + 1,
    );
    assert_eq!(
        resolved.tool_encoding.map(|fact| (fact.value, fact.source)),
        Some((ModelToolEncoding::Native, ModelMetadataSource::Configured))
    );
}

#[test]
fn a_learned_fact_is_saved_and_forgotten_with_the_others() {
    let store = Arc::new(RecordingStore::default());
    let registry = ModelMetadataRegistry::open(store.clone(), NOW);
    let model = route(PROVIDER, "model");
    registry.learn_function_tools_only(&model, NOW);

    let saved = store.saved.lock().last().cloned().unwrap();
    let reopened = ModelMetadataRegistry::open(
        Arc::new(RecordingStore {
            loaded: saved,
            saved: Mutex::default(),
        }),
        NOW + 1,
    );
    assert_eq!(
        reopened.tool_encoding(&model, NOW + 1),
        Some(ModelToolEncoding::Functions)
    );
    assert_eq!(
        reopened.forget_learned(&endpoint(PROVIDER), Some("model"), NOW + 2),
        1
    );
    assert_eq!(reopened.tool_encoding(&model, NOW + 2), None);
}

#[test]
fn function_tools_only_narrows_the_protocols_capabilities() {
    let native = ModelApiProtocol::Responses.tool_capabilities();
    let narrowed = native.with_function_tools_only();
    let expected = ToolProviderCapabilities {
        namespace_tools: false,
        native_tool_search: false,
        freeform_tools: false,
        hosted_web_search: false,
        ..native
    };
    assert_eq!(narrowed, expected);
    assert!(narrowed.function_tools, "functions are still sent");
    assert_eq!(narrowed.strict_json_schema, native.strict_json_schema);
}

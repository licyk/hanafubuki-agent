use hanafubuki_agent_web_search::{WebSearchCategory, WebSearchProvider};
use serde_json::json;

use super::{fetch, search};
use hanafubuki_agent_web_search::{DomainEngine, Platform, VideoSource};

fn source(arguments: serde_json::Value) -> Result<super::auxiliary::SourceKind, String> {
    let args: super::auxiliary::Arguments =
        serde_json::from_value(arguments).map_err(|e| e.to_string())?;
    super::auxiliary::source_of(&args).map_err(|e| e.to_string())
}

#[test]
fn one_source_search_resolves_platform_domain_and_video_sources() {
    use super::auxiliary::SourceKind;
    let platform = source(json!({"query": "rust", "source": "github"})).unwrap();
    assert!(matches!(platform, SourceKind::Platform(Platform::Github)));
    let domain = source(json!({"query": "serde", "source": "crates"})).unwrap();
    assert!(matches!(domain, SourceKind::Domain(DomainEngine::Crates)));
    let video = source(json!({"query": "rust", "source": "bing"})).unwrap();
    assert!(matches!(video, SourceKind::Video(VideoSource::Bing)));
    // The names the kinds had before `source` still resolve.
    let legacy = source(json!({"query": "rust", "platform": "reddit"})).unwrap();
    assert!(matches!(legacy, SourceKind::Platform(Platform::Reddit)));
    let legacy = source(json!({"query": "rust", "engine": "pypi"})).unwrap();
    assert!(matches!(legacy, SourceKind::Domain(DomainEngine::Pypi)));
    let legacy = source(json!({"query": "rust", "videoSource": "duckduckgo"})).unwrap();
    assert!(matches!(legacy, SourceKind::Video(VideoSource::Duckduckgo)));
    assert!(source(json!({"query": "rust"})).is_err());
    assert!(source(json!({"query": "rust", "source": "nowhere"})).is_err());
}

#[test]
fn web_search_arguments_are_bounded_and_default_nulls() {
    let (request, notes) = search::parse(&json!({
        "query": "  Rust async cancellation  ",
        "maximumResults": 10,
        "provider": "auto",
        "category": "it",
        "timeRange": "month",
        "region": "cn-zh"
    }))
    .unwrap();
    assert_eq!(request.query, "Rust async cancellation");
    assert!(notes.is_empty());

    let (defaults, _) = search::parse(&json!({
        "query": "defaults",
        "maximumResults": null,
        "provider": null,
        "category": null,
        "timeRange": null,
        "region": null
    }))
    .unwrap();
    assert_eq!(defaults.maximum_results, 5);
    assert_eq!(defaults.provider, WebSearchProvider::Auto);
    assert_eq!(defaults.category, WebSearchCategory::General);
    assert_eq!(defaults.time_range, None);
    assert_eq!(defaults.region, None);

    let (custom, _) = search::parse(&json!({"query":"valid","engine":"handbook"})).unwrap();
    assert_eq!(
        custom.provider,
        WebSearchProvider::Extension("handbook".into())
    );
    for arguments in [
        json!({"query": ""}),
        json!({"query": "   "}),
        json!({"query": "x".repeat(513)}),
        json!({"query": "bell\u{7}query"}),
        json!({"query": "valid", "region": ""}),
        json!({"query": "valid", "region": "x".repeat(17)}),
        json!({"query": "valid", "region": "cn_zh"}),
        json!("not an object"),
    ] {
        assert!(search::parse(&arguments).is_err(), "{arguments}");
    }
}

#[test]
fn web_search_clamps_its_result_limit_and_ignores_unknown_keys() {
    let (request, notes) = search::parse(&json!({
        "query": "valid", "maximumResults": 11, "provider": null, "category": null,
        "timeRange": null, "region": null
    }))
    .unwrap();
    assert_eq!(request.maximum_results, 10);
    assert_eq!(
        notes.notes(),
        ["maximumResults 11 is above its maximum; 10 was used"]
    );
    // The service's endpoint is configuration, never an argument: an extra
    // key changes nothing.
    let (plain, _) = search::parse(&json!({"query": "valid"})).unwrap();
    let (forged, _) = search::parse(
        &json!({"query": "valid", "endpoint": "http://127.0.0.1", "confirmed": true}),
    )
    .unwrap();
    assert_eq!(format!("{plain:?}"), format!("{forged:?}"));
}

#[test]
fn fetch_web_page_arguments_are_bounded_and_default_nulls() {
    let (request, _) = fetch::parse(&json!({
        "url": " https://example.com/reference#section ",
        "maximumContentBytes": 100000,
        "fromOffset": 4096,
        "contentGeneration": "a".repeat(64)
    }))
    .unwrap();
    assert_eq!(
        request.url.as_str(),
        "https://example.com/reference#section"
    );

    let (defaults, _) = fetch::parse(&json!({
        "url": "https://example.com/",
        "maximumContentBytes": null,
        "fromOffset": null,
        "contentGeneration": null
    }))
    .unwrap();
    assert_eq!(defaults.maximum_content_bytes, 50_000);
    assert_eq!(defaults.from_offset, 0);
    assert_eq!(defaults.content_generation, None);

    // URL safety and the paging contract stay strict.
    for arguments in [
        json!({"url": ""}),
        json!({"url": "file:///etc/passwd"}),
        json!({"url": "https://user:secret@example.com/"}),
        json!({"url": "https://example.com/", "fromOffset": 10}),
        json!({"url": "https://example.com/", "fromOffset": 10, "contentGeneration": "A".repeat(64)}),
        json!({"url": "https://example.com/", "fromOffset": null, "contentGeneration": "a".repeat(63)}),
    ] {
        assert!(fetch::parse(&arguments).is_err(), "{arguments}");
    }
}

#[test]
fn fetch_web_page_clamps_its_byte_limit_and_offset_to_their_caps() {
    let (request, notes) = fetch::parse(&json!({
        "url": "https://example.com/",
        "maximumContentBytes": 100001,
        "cursor": format!("{}:1048577", "a".repeat(64)),
    }))
    .unwrap();
    assert_eq!(request.maximum_content_bytes, 100_000);
    assert_eq!(request.from_offset, 1024 * 1024);
    assert_eq!(notes.notes().len(), 2, "{:?}", notes.notes());
    let (request, notes) = fetch::parse(&json!({
        "url": "https://example.com/", "maximumContentBytes": 0, "confirmed": true
    }))
    .unwrap();
    assert_eq!(request.maximum_content_bytes, 4);
    assert_eq!(
        notes.notes(),
        ["maximumContentBytes 0 is below its minimum; 4 was used"]
    );
}

#[test]
fn argument_errors_name_the_field() {
    assert_eq!(
        search::parse(&json!({"query": 7})).unwrap_err().to_string(),
        "invalid tool argument query: invalid type: integer `7`, expected a string"
    );
    assert_eq!(
        search::parse(&json!({"query": "x", "maximumResults": "many"}))
            .unwrap_err()
            .to_string(),
        "invalid tool argument maximumResults: must be an integer"
    );
    assert_eq!(
        fetch::parse(&json!([])).unwrap_err().to_string(),
        "tool arguments must be an object"
    );
}

/// Strict function schemas list every property as required-and-nullable;
/// an omitted nullable field means the same as `null`.
#[test]
fn omitted_nullable_fields_read_as_null() {
    let search = json!({
        "query": "strict schema",
        "maximumResults": null,
        "provider": null,
        "category": null,
        "timeRange": null,
        "region": null
    });
    let (complete, _) = search::parse(&search).unwrap();
    let mut missing = search;
    missing.as_object_mut().unwrap().remove("region");
    let (partial, _) = search::parse(&missing).unwrap();
    assert_eq!(format!("{complete:?}"), format!("{partial:?}"));

    let fetch_page = json!({
        "url": "https://example.com/",
        "maximumContentBytes": null,
        "cursor": null
    });
    fetch::parse(&fetch_page).unwrap();
    let mut missing = fetch_page;
    missing.as_object_mut().unwrap().remove("cursor");
    fetch::parse(&missing).unwrap();
}

#[test]
fn a_multi_engine_call_pools_its_engines() {
    // One engine: the single-search limit stays.
    assert!(!search::pools_engines(
        &json!({"query": "q", "engine": "bing"})
    ));
    assert!(!search::pools_engines(
        &json!({"query": "q", "engines": ["bing"]})
    ));
    // Several engines, or the `multi` provider, query the pool at once.
    assert!(search::pools_engines(
        &json!({"query": "q", "engines": ["bing", "exa"]})
    ));
    assert!(search::pools_engines(
        &json!({"query": "q", "engine": "multi"})
    ));
    assert!(search::pools_engines(
        &json!({"query": "q", "provider": "multi"})
    ));
}

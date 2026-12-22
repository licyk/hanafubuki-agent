// Ported from dsh-free-search 6ab5168 (MIT); adapted to hanafubuki-agent.
//
// The MIT License (MIT)
//
// Copyright (c) 2026 dsh-free-search contributors
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

//! The web plugin registers its tools while it runs and removes them when it
//! stops or is reconfigured.

use std::sync::Arc;

use hanafubuki_agent_contracts::{
    AgentMemoryContextEffect, RegistryService, ToolAvailability, ToolEffect, ToolPlanContext,
    ToolPresenterRegistry, ToolRegistry,
};
use hanafubuki_agent_plugin_web::{
    web_plugin, WebPluginConfig, WebProviderSetting, WebProxySetting,
};
use kardia_core::{Context, FiberState, PluginDef, Service};
use serde_json::Value;

async fn root_with_tools() -> (Context, Arc<ToolRegistry>) {
    let tools = Arc::new(ToolRegistry::default());
    let provided = tools.clone();
    let root = Context::new();
    let registry = PluginDef::new(move |ctx: Context, _| {
        let tools = provided.clone();
        async move {
            ctx.provide(hanafubuki_agent_plugin_web::sources::WebSourceRegistry::default())?;
            ctx.provide_arc(tools)?;
            ctx.provide(ToolPresenterRegistry::default())?;
            Ok(())
        }
    })
    .name("tools")
    .provides([
        hanafubuki_agent_plugin_web::sources::WebSourceRegistry::NAME,
        ToolRegistry::NAME,
        ToolPresenterRegistry::NAME,
    ]);
    root.plugin_def(&registry, Value::Null)
        .unwrap()
        .settled()
        .await
        .unwrap();
    (root, tools)
}

fn names(tools: &ToolRegistry) -> Vec<String> {
    let mut names = tools
        .registry()
        .snapshot()
        .items()
        .map(|tool| tool.descriptor().name.qualified())
        .collect::<Vec<_>>();
    names.sort();
    names
}

#[tokio::test]
async fn registers_web_tools_and_removes_them_when_stopped() {
    let (root, tools) = root_with_tools().await;
    let fiber = root
        .plugin_def(&web_plugin(None, None), Value::Null)
        .unwrap();
    fiber.settled().await.unwrap();
    assert_eq!(fiber.state(), FiberState::Active);
    assert_eq!(
        names(&tools),
        [
            "cache_search",
            "domain_search",
            "fetch_web_page",
            "free_search_test",
            "platform_search",
            "research",
            "video_search",
            "weather",
            "web_search"
        ]
    );
    for tool in tools.registry().snapshot().items() {
        let descriptor = tool.descriptor();
        assert_eq!(descriptor.effect, ToolEffect::ReadOnly);
        assert_eq!(
            descriptor.memory_effect,
            AgentMemoryContextEffect::PollutesContribution
        );
        // The engine probe spends paid-engine quota and the video search is
        // a niche beside web_search: both are discovered on demand.
        let deferred = matches!(
            descriptor.name.local_name(),
            "free_search_test" | "video_search"
        );
        assert_eq!(
            descriptor.exposure,
            if deferred {
                hanafubuki_agent_tool_contracts::ToolExposure::Deferred
            } else {
                hanafubuki_agent_tool_contracts::ToolExposure::Direct
            },
            "{}",
            descriptor.name.qualified()
        );
    }

    let config = WebPluginConfig {
        provider: WebProviderSetting::Duckduckgo,
        ..WebPluginConfig::default()
    };
    fiber
        .update(serde_json::to_value(config).unwrap())
        .unwrap()
        .await
        .unwrap();
    assert_eq!(fiber.state(), FiberState::Active);
    assert_eq!(
        names(&tools),
        [
            "cache_search",
            "domain_search",
            "fetch_web_page",
            "free_search_test",
            "platform_search",
            "research",
            "video_search",
            "weather",
            "web_search"
        ]
    );

    fiber.dispose().await.unwrap();
    assert!(names(&tools).is_empty());
    root.fiber().dispose().await.unwrap();
}

fn availability(tools: &ToolRegistry, name: &str) -> ToolAvailability {
    tools
        .registry()
        .snapshot()
        .items()
        .find(|tool| tool.descriptor().name.qualified() == name)
        .expect("the tool is registered")
        .availability(&ToolPlanContext::default())
}

#[tokio::test]
async fn an_unusable_searxng_endpoint_costs_only_web_search() {
    for config in [
        WebPluginConfig {
            provider: WebProviderSetting::Searxng,
            searxng_base_url: Some("not a url".to_string()),
            ..WebPluginConfig::default()
        },
        WebPluginConfig {
            provider: WebProviderSetting::Searxng,
            searxng_base_url: None,
            ..WebPluginConfig::default()
        },
    ] {
        let (root, tools) = root_with_tools().await;
        let fiber = root
            .plugin_def(
                &web_plugin(None, None),
                serde_json::to_value(&config).unwrap(),
            )
            .unwrap();
        fiber.settled().await.unwrap();
        assert_eq!(fiber.state(), FiberState::Active, "{config:?}");
        assert_eq!(
            names(&tools),
            [
                "cache_search",
                "domain_search",
                "fetch_web_page",
                "free_search_test",
                "platform_search",
                "research",
                "video_search",
                "weather",
                "web_search"
            ]
        );
        assert_eq!(
            availability(&tools, "web_search"),
            ToolAvailability::Omitted
        );
        assert_eq!(
            availability(&tools, "fetch_web_page"),
            ToolAvailability::Function
        );

        // A configuration that fixes the endpoint brings search back.
        fiber
            .update(serde_json::to_value(WebPluginConfig::default()).unwrap())
            .unwrap()
            .await
            .unwrap();
        assert_eq!(fiber.state(), FiberState::Active);
        assert_eq!(
            availability(&tools, "web_search"),
            ToolAvailability::Function
        );
        root.fiber().dispose().await.unwrap();
    }
}

#[tokio::test]
async fn a_configuration_fault_outside_search_still_fails_the_plugin() {
    let (root, tools) = root_with_tools().await;
    let config = WebPluginConfig {
        proxy: WebProxySetting::Explicit("not a proxy".to_string()),
        ..WebPluginConfig::default()
    };
    let fiber = root
        .plugin_def(
            &web_plugin(None, None),
            serde_json::to_value(config).unwrap(),
        )
        .unwrap();
    let _ = fiber.settled().await;
    assert_eq!(fiber.state(), FiberState::Failed);
    assert!(names(&tools).is_empty());
    root.fiber().dispose().await.unwrap();
}

#[tokio::test]
async fn native_search_sources_share_the_plan_route_and_retire_with_their_row() {
    use hanafubuki_agent_contracts::{CancellationToken, Register};
    use hanafubuki_agent_plugin_web::sources::*;
    use hanafubuki_agent_web_search::{WebSearchConfig, WebSearchProvider as E, WebSearchService};
    struct Fixture(bool);
    impl SearchSource for Fixture {
        fn search<'a>(
            &'a self,
            request: &'a WebSearchRequest,
            _: &'a CancellationToken,
        ) -> SourceFuture<'a> {
            Box::pin(async move {
                if !self.0 {
                    return Err(WebSearchError::InvalidResponse);
                }
                Ok(WebSearchResponse {
                    query: request.query.clone(),
                    results: vec![WebSearchResult {
                        title: "Handbook".into(),
                        snippet: "Entry".into(),
                        url: "https://example.org/entry".into(),
                        source: "book".into(),
                        engines: vec!["book".into()],
                        published_at: None,
                    }],
                    providers: vec![],
                    answers: vec![],
                    suggestions: vec![],
                    cache_hit: false,
                    uncertainty: None,
                    partial_failures: vec![],
                })
            })
        }
    }

    let (root, tools) = root_with_tools().await;
    let web = root
        .plugin_def(&web_plugin(None, None), Value::Null)
        .unwrap();
    web.settled().await.unwrap();
    let row = root
        .plugin_def(
            &PluginDef::new(|ctx: Context, _| async move {
                let registry = ctx.get::<WebSourceRegistry>()?;
                for (id, ok) in [("broken", false), ("book", true)] {
                    registry.register(WebSource {
                        description: "Offline fixture".into(),
                        id: id.into(),
                        source: Arc::new(Fixture(ok)),
                    })?;
                }
                Ok(())
            })
            .name("fixture-library")
            .inject(kardia_core::Inject::new().with(WebSourceRegistry::NAME)),
            Value::Null,
        )
        .unwrap();
    row.settled().await.unwrap();
    let snapshot = tools.registry().snapshot();
    let tool = snapshot
        .items()
        .find(|t| t.descriptor().name.local_name() == "web_search")
        .unwrap();
    let planned = tool.plan_snapshot().unwrap();
    assert!(
        planned.descriptor().input_schema["properties"]["engine"]["enum"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("book"))
    );
    let registry = root.get::<WebSourceRegistry>().unwrap();
    let book = E::from_id("book".into());
    let broken = E::from_id("broken".into());
    let mut config = WebSearchConfig::default();
    config.search.allowed_engines = vec![broken.clone(), book.clone()];
    config.search.en_pool = config.search.allowed_engines.clone();
    config.search.fallback_order = config.search.allowed_engines.clone();
    config.search.cache_enabled = false;
    let service = WebSearchService::new(config)
        .unwrap()
        .with_sources(registry.sources());
    let request = |provider| WebSearchRequest {
        engines: vec![broken.clone(), book.clone()],
        query: "plugin".into(),
        maximum_results: 5,
        provider,
        category: Default::default(),
        time_range: None,
        region: None,
    };
    for provider in [book.clone(), E::Auto, E::Multi] {
        let routed = service
            .search(request(provider.clone()), Default::default())
            .await
            .unwrap();
        assert_eq!(routed.results[0].title, "Handbook");
        if provider != book {
            assert!(routed.partial_failures.iter().any(|f| f.provider == broken));
        }
    }
    let cancelled = CancellationToken::default();
    cancelled.cancel();
    assert_eq!(
        service
            .search(request(book.clone()), cancelled)
            .await
            .unwrap_err(),
        WebSearchError::Cancelled
    );
    row.dispose().await.unwrap();
    assert!(tool.plan_snapshot().is_none());
    let retired = service
        .search(request(book.clone()), Default::default())
        .await;
    assert!(retired.is_err() || retired.unwrap().results.is_empty());
    root.fiber().dispose().await.unwrap();
}

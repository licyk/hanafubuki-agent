//! A native search-source row for an embedding host's plugin manifest.
use hanafubuki_agent::web_sources::{
    SearchSource, SourceFuture, WebSearchRequest, WebSearchResponse, WebSearchResult, WebSource,
    WebSourceRegistry,
};
use hanafubuki_agent_contracts::{CancellationToken, Register};
use kardia_core::{Context, Inject, PluginDef, Service};
use std::sync::Arc;

struct Handbook;
impl SearchSource for Handbook {
    fn search<'a>(
        &'a self,
        request: &'a WebSearchRequest,
        _: &'a CancellationToken,
    ) -> SourceFuture<'a> {
        Box::pin(async move {
            let mut results = Vec::new();
            if request.query.to_lowercase().contains("plugin") {
                results.push(WebSearchResult {
                    title: "Host plugins".into(),
                    url: "https://licyk.github.io/hanafubuki-agent/docs/host-plugins/".into(),
                    snippet: "Registering an Agent plugin in an embedding host.".into(),
                    source: "handbook".into(),
                    engines: vec!["handbook".into()],
                    published_at: None,
                });
            }
            Ok(WebSearchResponse {
                query: request.query.clone(),
                results,
                providers: vec![],
                answers: vec![],
                suggestions: vec![],
                partial_failures: vec![],
                cache_hit: false,
                uncertainty: None,
            })
        })
    }
}

fn handbook_plugin() -> PluginDef {
    PluginDef::new(|ctx: Context, _| async move {
        ctx.get::<WebSourceRegistry>()?.register(WebSource {
            description: "Search the embedding handbook".into(),
            id: "handbook".into(),
            source: Arc::new(Handbook),
        })?;
        Ok(())
    })
    .name("handbook-search")
    .inject(Inject::new().with(WebSourceRegistry::NAME))
}

fn main() {
    let _row = handbook_plugin();
}

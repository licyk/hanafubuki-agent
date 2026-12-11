use hanafubuki_agent_contracts::{
    CancellationToken, ExtensionPoint, PluginFaults, RegistrationError, Registry, RegistryEntry,
    RegistryService,
};
pub use hanafubuki_agent_web_search::{
    SearchSource, SourceFuture, WebSearchError, WebSearchRequest, WebSearchResponse,
    WebSearchResult,
};
use hanafubuki_agent_web_search::{SearchSources, WebSearchProvider};
use kardia_core::Service as _;
use std::sync::Arc;

pub struct WebSource {
    pub description: String,
    pub id: String,
    pub source: Arc<dyn SearchSource>,
}

#[derive(kardia_macros::Service, Default)]
#[service(name = "web-search-sources")]
pub struct WebSourceRegistry(Registry<WebSource>);
impl WebSourceRegistry {
    pub fn with_faults(faults: Arc<PluginFaults>) -> Self {
        Self(Registry::with_faults(faults))
    }
    pub fn sources(&self) -> SearchSources {
        let snapshot = self.0.snapshot();
        SearchSources {
            revision: snapshot.revision(),
            external: snapshot
                .entries()
                .iter()
                .filter(|e| !e.is_retired())
                .map(|e| {
                    (
                        e.item().id.clone(),
                        hanafubuki_agent_web_search::SearchSourceEntry {
                            description: e.item().description.clone(),
                            handler: Arc::new(Leased(e.clone())),
                        },
                    )
                })
                .collect(),
        }
    }
}
impl RegistryService for WebSourceRegistry {
    type Item = WebSource;
    fn registry(&self) -> &Registry<WebSource> {
        &self.0
    }
    fn admit(existing: &[&WebSource], item: &WebSource) -> Result<(), RegistrationError> {
        if !matches!(
            WebSearchProvider::from_id(item.id.clone()),
            WebSearchProvider::Extension(_)
        ) || existing.iter().any(|e| e.id == item.id)
        {
            return Err(RegistrationError::Duplicate {
                registry: Self::NAME,
                identity: item.id.clone(),
            });
        }
        Ok(())
    }
}
struct Leased(Arc<RegistryEntry<WebSource>>);
impl SearchSource for Leased {
    fn search<'a>(
        &'a self,
        request: &'a WebSearchRequest,
        cancellation: &'a CancellationToken,
    ) -> SourceFuture<'a> {
        Box::pin(async move {
            let _lease =
                self.0
                    .acquire(cancellation)
                    .ok_or(WebSearchError::InvalidConfiguration(
                        "search source retired",
                    ))?;
            self.0
                .guard_async(ExtensionPoint::ToolInvoke, |source| {
                    source.source.search(request, cancellation)
                })
                .await
                .map_err(|_| WebSearchError::InvalidConfiguration("search source failed"))?
        })
    }
}

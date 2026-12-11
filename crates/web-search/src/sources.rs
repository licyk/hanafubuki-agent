use crate::{WebSearchError, WebSearchProvider, WebSearchRequest, WebSearchResponse};
use hanafubuki_agent_foundation::cancellation::CancellationToken;
use std::{collections::BTreeMap, future::Future, pin::Pin, sync::Arc};

pub type SourceFuture<'a> =
    Pin<Box<dyn Future<Output = Result<WebSearchResponse, WebSearchError>> + Send + 'a>>;
pub trait SearchSource: Send + Sync {
    fn search<'a>(
        &'a self,
        request: &'a WebSearchRequest,
        cancellation: &'a CancellationToken,
    ) -> SourceFuture<'a>;
}

/// Frozen per model request so the advertised IDs and the called sources agree.
#[derive(Clone, Default)]
pub struct SearchSources {
    pub revision: u64,
    pub external: BTreeMap<String, SearchSourceEntry>,
}

#[derive(Clone)]
pub struct SearchSourceEntry {
    pub description: String,
    pub handler: Arc<dyn SearchSource>,
}

pub(crate) enum ResolvedSource<'a> {
    Builtin,
    Extension(&'a SearchSourceEntry),
}

impl SearchSources {
    pub(crate) fn resolve(&self, id: &WebSearchProvider) -> Option<ResolvedSource<'_>> {
        match id {
            WebSearchProvider::Extension(id) => {
                self.external.get(id).map(ResolvedSource::Extension)
            }
            WebSearchProvider::Auto | WebSearchProvider::Multi => None,
            _ => Some(ResolvedSource::Builtin),
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> {
        WebSearchProvider::ALL
            .iter()
            .map(WebSearchProvider::id)
            .chain(self.external.keys().map(String::as_str))
    }

    pub(crate) fn available(&self, id: &WebSearchProvider) -> bool {
        match id {
            WebSearchProvider::Extension(id) => self.external.contains_key(id),
            _ => true,
        }
    }
}

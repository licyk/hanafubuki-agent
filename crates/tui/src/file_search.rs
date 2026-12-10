// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use crate::agent_bridge::AgentBridge;
pub(crate) use hanafubuki_agent_foundation::file_match::FileMatch;
use tokio::sync::watch;

#[derive(Default)]
pub(crate) struct FileSearchManager {
    key: u64,
    queries: Option<watch::Sender<String>>,
}
impl FileSearchManager {
    pub(crate) fn clear(&mut self) {
        self.queries = None;
    }

    pub(crate) fn accepts(&self, key: u64) -> bool {
        self.queries.is_some() && self.key == key
    }

    pub(crate) fn on_user_query(&mut self, query: String, bridge: &AgentBridge) {
        if query.is_empty() {
            self.clear();
        } else if let Some(queries) = self.queries.as_ref().filter(|queries| !queries.is_closed()) {
            queries.send_if_modified(|current| {
                if *current == query {
                    return false;
                }
                *current = query;
                true
            });
        } else {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            self.key = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.queries = Some(bridge.start_file_search(self.key, query));
        }
    }
}

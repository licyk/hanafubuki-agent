use super::{decode, method, AppServer, Frame, RpcError, Value};
use hanafubuki_agent::mention_search::FileSearchSnapshot;
use hanafubuki_agent_app_server_protocol::payload::{MentionSearchParams, MentionSearchResults};
use std::sync::Arc;

impl AppServer {
    pub(super) fn mention_search(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: MentionSearchParams = decode(params)?;
        let key = params.search_id;
        if params.query.is_empty() {
            self.mention_searches.remove(&key);
            return Ok(Value::Null);
        }
        let owner = params.session_id.map(|id| self.known(id)).transpose()?;
        if let Some((session, search)) = self.mention_searches.get(&key) {
            if *session == owner {
                search.update_query(&params.query);
                return Ok(Value::Null);
            }
        }
        let outbound = self
            .outbound
            .clone()
            .ok_or_else(|| RpcError::internal("missing connection"))?;
        let report = move |snapshot: &FileSearchSnapshot| {
            let results = MentionSearchResults {
                search_id: key,
                query: snapshot.query.clone(),
                matches: snapshot.matches.clone(),
            };
            if let Ok(value) = serde_json::to_value(results) {
                let _ = outbound.send(Frame::notification(
                    method::METHOD_MENTION_MATCHES,
                    Some(value),
                ));
            }
        };
        let search = self
            .agent
            .start_mention_search(owner, Arc::new(report))
            .map_err(RpcError::internal)?;
        search.update_query(&params.query);
        self.mention_searches.insert(key, (owner, search));
        Ok(Value::Null)
    }
}

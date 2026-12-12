//! The Agent's own methods as a guest calls them (`session.list`): the
//! facade's side of [`AgentActionsPort`], over the kernel's conversations.
//!
//! A session listing is read-only and answers what a person picking a
//! conversation sees: its id, its title, when it was last updated, and
//! whether it is archived. Nothing a guest changes is here; that is a tool.

use std::sync::Arc;

use hanafubuki_agent_kernel::{
    AgentHistorySortDirection, AgentService, AgentSessionLifecycle, AgentSessionListRequest,
    AgentSessionPage, AgentSessionParentFilter,
};
use hanafubuki_agent_plugin_packages::AgentActionsPort;
use parking_lot::Mutex;
use serde_json::{json, Value};

/// The sessions one call answers at most: the kernel's own page bound.
const PAGE_SIZE: usize = 50;

/// The kernel's sessions, which the guest host is built before: the slot is
/// filled once the kernel exists, and a call before then says so.
#[derive(Clone, Default)]
pub(crate) struct GuestActions(Arc<Mutex<Option<AgentService>>>);

impl GuestActions {
    pub(crate) fn fill(&self, core: AgentService) {
        *self.0.lock() = Some(core);
    }

    fn core(&self, id: &str) -> Result<AgentService, String> {
        self.0
            .lock()
            .clone()
            .ok_or_else(|| format!("the Agent's sessions are not ready for plugin {id} yet"))
    }
}

impl AgentActionsPort for GuestActions {
    fn call(&self, id: &str, method: &str, args: Value) -> Result<Value, String> {
        match method {
            "session.list" => self.sessions(id, &args),
            other => Err(format!(
                "the Agent has no method {other} for plugin {id}; `session.list` is the one it offers"
            )),
        }
    }
}

impl GuestActions {
    /// The newest sessions first, `limit` of them, from `cursor`.
    fn sessions(&self, id: &str, args: &Value) -> Result<Value, String> {
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(PAGE_SIZE, |limit| limit as usize)
            .clamp(1, PAGE_SIZE);
        let page = self
            .core(id)?
            .list_sessions_page(AgentSessionListRequest {
                with_turns: false,
                page_size: limit,
                cursor: args
                    .get("cursor")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                lifecycle: AgentSessionLifecycle::Available,
                direction: AgentHistorySortDirection::Descending,
                search: args
                    .get("search")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                parent: AgentSessionParentFilter::TopLevel,
                cwd: None,
            })
            .map_err(|error| error.to_string())?;
        Ok(page_of(&page))
    }
}

/// A page as a guest reads it: id, title and the fields a list shows.
fn page_of(page: &AgentSessionPage) -> Value {
    let sessions = page
        .sessions
        .iter()
        .map(|session| {
            json!({
                "id": session.session_id.to_string(),
                "title": session.title.as_ref().map(|title| title.value.clone()),
                "updatedAt": session.updated_at,
                "lifecycle": session.lifecycle,
                "cwd": session.cwd,
            })
        })
        .collect::<Vec<_>>();
    json!({ "sessions": sessions, "nextCursor": page.next_cursor })
}

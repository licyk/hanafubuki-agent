//! Full read/write Host Bridge RPC implementation for v2 extensions and WASM
//! guests (Decision 3 = Plan B). Bridges `POST /v1/rpc` directly to
//! `AgentApplicationService` covering workspace filesystem, session lifecycle,
//! skills, MCP, roles, providers, memory, goals, worktrees, plugins, packages,
//! and settings.

use std::path::PathBuf;
use std::sync::Arc;

use hanafubuki_agent_foundation::blocking::run_blocking_operation;
use hanafubuki_agent_foundation::paths::ResolvedPath;
use hanafubuki_agent_kernel::{
    AgentHistorySortDirection, AgentSessionId, AgentSessionLifecycle, AgentSessionListRequest,
    AgentSessionMode, AgentSessionParentFilter, AgentSessionTitleRenameRequest,
};
use hanafubuki_agent_plugin_packages::{BridgeFuture, HostBridgePort};
use hanafubuki_agent_workspace_fs::{
    ListDirectoryRequest, ReadFileRequest, SearchTextRequest, WorkspaceFsRequest,
    WorkspaceFsResult, DEFAULT_READ_LINES, DEFAULT_READ_PAGE_BYTES, MAX_DIRECTORY_DEPTH,
    MAX_LIST_ENTRIES,
};
use parking_lot::Mutex;
use serde_json::{json, Value};

use crate::plugins::AgentGoalBudgets;
use crate::service::AgentApplicationService;
use crate::session_driver::Discard;

const MAX_SESSION_PAGE: usize = 100;

/// Thread-safe handle populated once `AgentApplicationService` is constructed
/// and cleared on `shutdown_plugins` to avoid retaining cyclic references.
#[derive(Clone, Default)]
pub(crate) struct AgentHostBridge(Arc<Mutex<Option<AgentApplicationService>>>);

impl AgentHostBridge {
    pub(crate) fn fill(&self, service: AgentApplicationService) {
        *self.0.lock() = Some(service);
    }

    pub(crate) fn clear(&self) {
        *self.0.lock() = None;
    }

    fn service(&self, plugin_id: &str) -> Result<AgentApplicationService, String> {
        self.0
            .lock()
            .clone()
            .ok_or_else(|| format!("the Agent host bridge is not ready for plugin {plugin_id}"))
    }
}

impl HostBridgePort for AgentHostBridge {
    fn call<'a>(&'a self, plugin_id: &'a str, method: &'a str, params: Value) -> BridgeFuture<'a> {
        let plugin_id = plugin_id.to_string();
        let method = method.to_string();
        let bridge = self.clone();
        Box::pin(async move {
            let service = bridge.service(&plugin_id)?;
            dispatch(&service, &plugin_id, &method, params).await
        })
    }
}

async fn dispatch(
    s: &AgentApplicationService,
    plugin_id: &str,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    match method {
        // Workspace filesystem
        "fs.roots" => fs_roots(s).await,
        "fs.list" | "workspace.list" => fs_list(s, &params),
        "fs.read" | "workspace.read" => fs_read(s, &params),
        "fs.search" | "workspace.search" => fs_search(s, &params),

        // Sessions (full read + write lifecycle)
        "session.list" => session_list(s, &params),
        "session.live" => to_json(s.live_session_summaries()),
        "session.snapshot" => session_snapshot(s, &params),
        "session.create" => session_create(s, &params).await,
        "session.prompt" => session_prompt(s, &params).await,
        "session.cancel" => session_cancel(s, &params).await,
        "session.rename" => session_rename(s, &params),
        "session.archive" => session_archive(s, &params),
        "session.restore" => session_restore(s, &params),
        "session.delete" => session_delete(s, &params),
        "session.setMode" => session_set_mode(s, &params),
        "session.workingDirectory.get" => session_cwd_get(s, &params).await,

        // Skills, MCP, roles, providers, memory, goals, worktrees, plugins, packages, settings
        "skills.list" => to_json(s.list_skills()?),
        "mcp.snapshot" => to_json(s.mcp_snapshot().await?),
        "roles.list" => {
            let catalog = s.roles();
            let list: Vec<Value> = catalog
                .roles()
                .map(|role| {
                    json!({
                        "name": role.name,
                        "description": role.description,
                    })
                })
                .collect();
            Ok(Value::Array(list))
        }
        "providers.registry" => to_json(s.provider_registry_snapshot().await?),
        "memory.status" => to_json(s.memory_status()?),
        "memory.reset" => {
            let expected = params
                .get("expectedGeneration")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            to_json(s.reset_memory(expected)?)
        }
        "goal.get" => {
            let id = required_session_id(&params)?;
            to_json(s.goal(id).await.map_err(|e| e.to_string())?)
        }
        "goal.set" => goal_set(s, &params).await,
        "goal.clear" => {
            let id = required_session_id(&params)?;
            let cleared = s.clear_goal(id).await.map_err(|e| e.to_string())?;
            Ok(json!({ "cleared": cleared }))
        }
        "goal.pause" => {
            let id = required_session_id(&params)?;
            to_json(s.pause_goal(id).await.map_err(|e| e.to_string())?)
        }
        "goal.resume" => {
            let id = required_session_id(&params)?;
            to_json(s.resume_goal(id).await.map_err(|e| e.to_string())?)
        }
        "worktree.list" => to_json(s.worktree_list().await.map_err(|e| e.to_string())?),
        "worktree.create" => {
            let owner = optional_session_id(&params);
            to_json(s.worktree_create(owner).await.map_err(|e| e.to_string())?)
        }
        "worktree.remove" => {
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .ok_or("worktree.remove requires `path`")?;
            s.worktree_remove(PathBuf::from(path))
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true }))
        }
        "plugins.status" => to_json(s.plugin_status()),
        "packages.status" => to_json(s.packages().await?),
        "settings.catalog" => to_json(s.settings_catalog().await?),
        "settings.view" => to_json(s.settings_view().await?),
        "settings.get" => {
            let settings = s.config.settings()?;
            let entry = settings
                .plugins
                .packages
                .get(plugin_id)
                .and_then(|pkg| pkg.settings.clone())
                .unwrap_or_default();
            Ok(Value::Object(entry))
        }
        "settings.patch" => settings_patch(s, plugin_id, params).await,
        "settings.write" => {
            let write: hanafubuki_agent_config::SettingsWrite =
                serde_json::from_value(params).map_err(|error| error.to_string())?;
            s.write_setting_values(write).await?;
            Ok(json!({ "ok": true }))
        }
        other => Err(format!(
            "unknown host bridge RPC method `{other}` for plugin {plugin_id}"
        )),
    }
}

async fn fs_roots(s: &AgentApplicationService) -> Result<Value, String> {
    let workspace = s.workspace.clone();
    let roots = run_blocking_operation(s.blocking.as_ref(), "host bridge fs.roots", move || {
        workspace.roots()
    })
    .await
    .and_then(|res| res)?;
    let list: Vec<String> = roots
        .roots()
        .iter()
        .filter_map(|root| ResolvedPath::resolve(root).ok())
        .map(|root| root.native_text().to_string())
        .collect();
    Ok(json!({ "roots": list }))
}

fn fs_list(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let path = params.get("path").and_then(Value::as_str).unwrap_or(".");
    let depth = params
        .get("depth")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, MAX_DIRECTORY_DEPTH as u64) as usize;
    let max_entries = params
        .get("maxEntries")
        .and_then(Value::as_u64)
        .unwrap_or(MAX_LIST_ENTRIES as u64)
        .clamp(1, MAX_LIST_ENTRIES as u64) as usize;
    let request = WorkspaceFsRequest::ListDirectory(ListDirectoryRequest {
        path: path.to_string(),
        max_depth: depth,
        max_entries,
    });
    match s.files.execute(&request, None, &Default::default()) {
        Ok(WorkspaceFsResult::DirectoryListing(listing)) => to_json(listing),
        Ok(other) => Err(format!("unexpected workspace.list response: {other:?}")),
        Err(error) => Err(error.to_string()),
    }
}

fn fs_read(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let path = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or("fs.read requires `path`")?;
    let offset = params
        .get("startLine")
        .or_else(|| params.get("offset"))
        .and_then(Value::as_u64)
        .unwrap_or(1);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_READ_LINES);
    let request = WorkspaceFsRequest::ReadFile(ReadFileRequest {
        path: path.to_string(),
        offset,
        limit,
        max_bytes: DEFAULT_READ_PAGE_BYTES,
    });
    match s.files.execute(&request, None, &Default::default()) {
        Ok(WorkspaceFsResult::FileRead(read)) => to_json(read),
        Ok(other) => Err(format!("unexpected workspace.read response: {other:?}")),
        Err(error) => Err(error.to_string()),
    }
}

fn fs_search(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let path = params.get("path").and_then(Value::as_str).unwrap_or(".");
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .ok_or("fs.search requires `query`")?;
    let depth = params
        .get("depth")
        .and_then(Value::as_u64)
        .unwrap_or(8)
        .clamp(1, MAX_DIRECTORY_DEPTH as u64) as usize;
    let request = WorkspaceFsRequest::SearchText(SearchTextRequest {
        path: path.to_string(),
        query: query.to_string(),
        max_depth: Some(depth),
        max_results: 200,
        max_bytes: Some(4 * 1024 * 1024),
    });
    match s.files.execute(&request, None, &Default::default()) {
        Ok(WorkspaceFsResult::SearchResults(results)) => to_json(results),
        Ok(other) => Err(format!("unexpected workspace.search response: {other:?}")),
        Err(error) => Err(error.to_string()),
    }
}

fn session_list(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .clamp(1, MAX_SESSION_PAGE as u64) as usize;
    let page = s
        .list_sessions_page(AgentSessionListRequest {
            with_turns: params
                .get("withTurns")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            page_size: limit,
            cursor: params
                .get("cursor")
                .and_then(Value::as_str)
                .map(str::to_string),
            lifecycle: AgentSessionLifecycle::Available,
            direction: AgentHistorySortDirection::Descending,
            search: params
                .get("search")
                .and_then(Value::as_str)
                .map(str::to_string),
            parent: AgentSessionParentFilter::TopLevel,
            cwd: params
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
        .map_err(|error| error.to_string())?;
    let sessions: Vec<Value> = page
        .sessions
        .iter()
        .map(|entry| {
            json!({
                "id": entry.session_id.value(),
                "title": entry.title.as_ref().map(|t| t.value.clone()),
                "updatedAt": entry.updated_at,
                "lifecycle": entry.lifecycle,
                "cwd": entry.cwd,
            })
        })
        .collect();
    Ok(json!({ "sessions": sessions, "nextCursor": page.next_cursor }))
}

fn session_snapshot(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let id = required_session_id(params)?;
    let snapshot = s.core.snapshot(id).map_err(|error| error.to_string())?;
    to_json(snapshot)
}

async fn session_create(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let mode = match params.get("mode").and_then(Value::as_str) {
        Some("plan") => AgentSessionMode::Plan,
        _ => AgentSessionMode::Default,
    };
    let role = params
        .get("role")
        .and_then(Value::as_str)
        .map(str::to_string);
    let model = params
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_string);
    let paths = params
        .get("cwd")
        .and_then(Value::as_str)
        .map(|p| vec![p.to_string()]);
    let snapshot = s
        .create_session_with_options(mode, role, model, paths, None)
        .await?;
    to_json(snapshot)
}

async fn session_prompt(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let session_id = required_session_id(params)?;
    let prompt = params
        .get("prompt")
        .or_else(|| params.get("text"))
        .and_then(Value::as_str)
        .ok_or("session.prompt requires `prompt`")?
        .to_string();
    let outcome = s
        .start_turn(session_id, crate::AgentTurnInput::from(prompt))
        .await
        .map_err(|error| error.to_string())?;
    to_json(outcome)
}

async fn session_cancel(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let session_id = required_session_id(params)?;
    let snap = s
        .core
        .snapshot(session_id)
        .map_err(|error| error.to_string())?;
    let Some(turn) = snap.turn.as_ref() else {
        return Ok(json!({ "cancelled": false }));
    };
    let outcome = s
        .cancel_turn(session_id, turn.id, snap.generation)
        .await
        .map_err(|error| error.to_string())?;
    to_json(outcome)
}

fn session_rename(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let session_id = required_session_id(params)?;
    let title = params
        .get("title")
        .and_then(Value::as_str)
        .ok_or("session.rename requires `title`")?
        .to_string();
    let snap = s
        .core
        .snapshot(session_id)
        .map_err(|error| error.to_string())?;
    let updated = s.rename_session(
        AgentSessionTitleRenameRequest {
            session_id,
            generation: snap.generation,
            revision: snap.revision,
            title,
        },
        &Discard,
    )?;
    to_json(updated)
}

fn session_archive(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let session_id = required_session_id(params)?;
    let snap = s
        .core
        .snapshot(session_id)
        .map_err(|error| error.to_string())?;
    let summary = s
        .archive_session(session_id, snap.generation, snap.revision)
        .map_err(|error| error.to_string())?;
    to_json(summary)
}

fn session_restore(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let session_id = required_session_id(params)?;
    let snap = s
        .core
        .snapshot(session_id)
        .map_err(|error| error.to_string())?;
    let summary = s
        .restore_session(session_id, snap.generation, snap.revision)
        .map_err(|error| error.to_string())?;
    to_json(summary)
}

fn session_delete(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let session_id = required_session_id(params)?;
    let snap = s
        .core
        .snapshot(session_id)
        .map_err(|error| error.to_string())?;
    let deleted = s
        .delete_session_confirmed(session_id, snap.generation, snap.revision)
        .map_err(|error| error.to_string())?;
    to_json(deleted)
}

fn session_set_mode(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let session_id = required_session_id(params)?;
    let mode = match params.get("mode").and_then(Value::as_str) {
        Some("plan") => AgentSessionMode::Plan,
        Some("default") => AgentSessionMode::Default,
        _ => return Err("session.setMode requires `mode` (\"default\" or \"plan\")".into()),
    };
    let snap = s
        .core
        .snapshot(session_id)
        .map_err(|error| error.to_string())?;
    let updated = s.set_session_mode(session_id, snap.generation, snap.revision, mode)?;
    to_json(updated)
}

async fn session_cwd_get(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let session_id = required_session_id(params)?;
    let roots = s
        .driver
        .workspace_roots_async(session_id)
        .await
        .map_err(|error| error.to_string())?;
    Ok(json!({ "path": roots.primary().to_string_lossy() }))
}

async fn goal_set(s: &AgentApplicationService, params: &Value) -> Result<Value, String> {
    let session_id = required_session_id(params)?;
    let objective = params
        .get("objective")
        .and_then(Value::as_str)
        .ok_or("goal.set requires `objective`")?
        .to_string();
    let budgets = AgentGoalBudgets {
        token_budget: params.get("tokenBudget").and_then(Value::as_u64),
        time_budget_seconds: params
            .get("timeBudgetSeconds")
            .or_else(|| params.get("maxDurationSecs"))
            .and_then(Value::as_u64),
    };
    to_json(
        s.set_goal(session_id, objective, budgets)
            .await
            .map_err(|e| e.to_string())?,
    )
}

async fn settings_patch(
    s: &AgentApplicationService,
    plugin_id: &str,
    params: Value,
) -> Result<Value, String> {
    let patch = params
        .as_object()
        .cloned()
        .ok_or("settings.patch expects a JSON object")?;
    let id =
        hanafubuki_agent_packages::PluginId::parse(plugin_id).map_err(|error| error.to_string())?;
    let config = s.config.clone();
    run_blocking_operation(
        s.blocking.as_ref(),
        "host bridge settings.patch",
        move || {
            let settings = config.settings()?;
            let mut entry = settings
                .plugins
                .packages
                .get(&id.key())
                .cloned()
                .unwrap_or_default();
            let mut map = entry.settings.clone().unwrap_or_default();
            for (k, v) in patch {
                if v.is_null() {
                    map.remove(&k);
                } else {
                    map.insert(k, v);
                }
            }
            entry.settings = Some(map.clone());
            config.set_package_settings(&id, Some(&entry))?;
            Ok::<_, String>(Value::Object(map))
        },
    )
    .await?
}

fn optional_session_id(params: &Value) -> Option<AgentSessionId> {
    params
        .get("sessionId")
        .and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|s| s.parse::<u64>().ok()))
        })
        .map(AgentSessionId::new)
}

fn required_session_id(params: &Value) -> Result<AgentSessionId, String> {
    optional_session_id(params).ok_or_else(|| "missing numeric `sessionId`".to_string())
}

fn to_json<T: serde::Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

//! Local loopback HTTP + WebSocket Host Bridge (`127.0.0.1:<port>`) served to
//! running v2 extension processes.

pub(crate) mod port;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use constant_time_eq::constant_time_eq;
use futures_util::StreamExt;
use hanafubuki_agent_contracts::extensions::{
    ContributionSnapshot, NotifyLevel, StatusTone, StatusWidget, StatusWidgetRegistry,
};
use hanafubuki_agent_foundation::paths::ResolvedPath;
use parking_lot::RwLock;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::{broadcast, oneshot};

pub use port::{BridgeFuture, ContributionSink, HostBridgeNotification, HostBridgePort};

const EVENT_CHANNEL_CAPACITY: usize = 256;

#[derive(Clone)]
struct TokenEntry {
    owner: String,
    data_root: PathBuf,
    settings: Map<String, Value>,
}

#[derive(Clone)]
struct BridgeState {
    tokens: Arc<RwLock<HashMap<String, TokenEntry>>>,
    rpc: Option<Arc<dyn HostBridgePort>>,
    contributions: Arc<RwLock<Option<Arc<dyn ContributionSink>>>>,
    status_widgets: Arc<RwLock<Option<Arc<StatusWidgetRegistry>>>>,
    events: broadcast::Sender<Value>,
    workspace: crate::spawn::WorkspaceRoots,
}

/// Running loopback Host Bridge instance shared by every v2 extension of one
/// Agent instance.
pub(crate) struct HostBridgeServer {
    address: SocketAddr,
    state: BridgeState,
    shutdown: parking_lot::Mutex<Option<oneshot::Sender<()>>>,
}

impl HostBridgeServer {
    /// Starts listening on `127.0.0.1:0` on the current tokio runtime.
    pub(crate) async fn start(
        rpc: Option<Arc<dyn HostBridgePort>>,
        workspace: crate::spawn::WorkspaceRoots,
        status_widgets: Option<Arc<StatusWidgetRegistry>>,
        contributions: Option<Arc<dyn ContributionSink>>,
    ) -> Result<Arc<Self>, String> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|error| format!("host bridge failed to bind loopback port: {error}"))?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("host bridge has no local address: {error}"))?;
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let state = BridgeState {
            tokens: Arc::new(RwLock::new(HashMap::new())),
            rpc,
            contributions: Arc::new(RwLock::new(contributions)),
            status_widgets: Arc::new(RwLock::new(status_widgets)),
            events,
            workspace,
        };
        let router = Router::new()
            .route("/v1/health", get(health))
            .route("/v1/contributions", put(put_contributions))
            .route("/v1/status/update", post(post_status_update))
            .route("/v1/ui/notify", post(post_ui_notify))
            .route("/v1/rpc", post(post_rpc))
            .route("/v1/events", get(get_events))
            .with_state(state.clone());
        let (tx, rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let server = axum::serve(listener, router).with_graceful_shutdown(async move {
                let _ = rx.await;
            });
            if let Err(error) = server.await {
                log::warn!("extension host bridge exited with error: {error}");
            }
        });
        Ok(Arc::new(Self {
            address,
            state,
            shutdown: parking_lot::Mutex::new(Some(tx)),
        }))
    }

    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    #[allow(dead_code, reason = "wired in phase 2 dynamic contributions")]
    pub(crate) fn set_contribution_sink(&self, sink: Option<Arc<dyn ContributionSink>>) {
        *self.state.contributions.write() = sink;
    }

    #[allow(
        dead_code,
        reason = "used when re-attaching status widgets across mounts"
    )]
    pub(crate) fn set_status_widgets(&self, widgets: Option<Arc<StatusWidgetRegistry>>) {
        *self.state.status_widgets.write() = widgets;
    }

    /// Issues a fresh per-process Bearer token for `owner`, revoking any prior
    /// token held by `owner`.
    pub(crate) fn issue_token(
        &self,
        owner: &str,
        data_root: PathBuf,
        settings: Map<String, Value>,
    ) -> String {
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let mut tokens = self.state.tokens.write();
        tokens.retain(|_, entry| entry.owner != owner);
        tokens.insert(
            token.clone(),
            TokenEntry {
                owner: owner.to_string(),
                data_root,
                settings,
            },
        );
        token
    }

    pub(crate) fn update_settings(&self, owner: &str, settings: Map<String, Value>) {
        let mut tokens = self.state.tokens.write();
        for entry in tokens.values_mut() {
            if entry.owner == owner {
                entry.settings = settings.clone();
            }
        }
        drop(tokens);
        self.emit_event(json!({
            "event": "settings.changed",
            "owner": owner,
            "settings": Value::Object(settings),
        }));
    }

    pub(crate) fn revoke_owner(&self, owner: &str) {
        self.state
            .tokens
            .write()
            .retain(|_, entry| entry.owner != owner);
        if let Some(widgets) = self.state.status_widgets.read().as_ref() {
            widgets.clear_owner(owner);
        }
    }

    pub(crate) fn emit_event(&self, event: Value) {
        let _ = self.state.events.send(event);
    }

    pub(crate) fn shutdown(&self) {
        if let Some(tx) = self.shutdown.lock().take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for HostBridgeServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl BridgeState {
    fn authenticate(&self, headers: &HeaderMap, query_token: Option<&str>) -> Option<TokenEntry> {
        let presented = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|text| text.strip_prefix("Bearer "))
            .or(query_token)?;
        let presented_bytes = presented.as_bytes();
        let tokens = self.tokens.read();
        for (expected, entry) in tokens.iter() {
            if constant_time_eq(expected.as_bytes(), presented_bytes) {
                return Some(entry.clone());
            }
        }
        None
    }
}

async fn health() -> impl IntoResponse {
    Json(json!({ "ok": true, "protocol": "hanafubuki-agent-host/1" }))
}

async fn put_contributions(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    Json(snapshot): Json<ContributionSnapshot>,
) -> impl IntoResponse {
    let Some(entry) = state.authenticate(&headers, None) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        );
    };
    let sink = state.contributions.read().clone();
    match sink {
        Some(sink) => match sink.apply(&entry.owner, snapshot).await {
            Ok(()) => (StatusCode::OK, Json(json!({ "ok": true }))),
            Err(error) => (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))),
        },
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "contribution sink is not mounted" })),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StatusUpdateRequest {
    id: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    tone: Option<StatusTone>,
    #[serde(default)]
    tooltip: Option<String>,
    #[serde(default)]
    remove: bool,
}

async fn post_status_update(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    Json(body): Json<StatusUpdateRequest>,
) -> impl IntoResponse {
    let Some(entry) = state.authenticate(&headers, None) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        );
    };
    if body.id.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "status widget id must not be empty" })),
        );
    }
    let Some(registry) = state.status_widgets.read().clone() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "status widget registry is not mounted" })),
        );
    };
    if body.remove || body.text.as_deref().is_none_or(|t| t.trim().is_empty()) {
        registry.remove(&entry.owner, &body.id);
    } else {
        registry.upsert(StatusWidget {
            owner: entry.owner,
            id: body.id,
            label: body.label,
            text: body.text.unwrap_or_default(),
            tone: body.tone,
            tooltip: body.tooltip,
        });
    }
    (StatusCode::OK, Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NotifyRequest {
    #[serde(default)]
    level: NotifyLevel,
    message: String,
}

async fn post_ui_notify(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    Json(body): Json<NotifyRequest>,
) -> impl IntoResponse {
    let Some(entry) = state.authenticate(&headers, None) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        );
    };
    log::info!(
        "extension {} notification ({:?}): {}",
        entry.owner,
        body.level,
        body.message
    );
    let _ = state.events.send(json!({
        "event": "ui.notify",
        "owner": entry.owner,
        "level": body.level,
        "message": body.message,
    }));
    (StatusCode::OK, Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RpcRequest {
    method: String,
    #[serde(default)]
    params: Value,
}

async fn post_rpc(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    Json(body): Json<RpcRequest>,
) -> impl IntoResponse {
    let Some(entry) = state.authenticate(&headers, None) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        );
    };
    match body.method.as_str() {
        "host.info" => {
            let roots: Vec<String> = (state.workspace)()
                .iter()
                .filter_map(|root| ResolvedPath::resolve(root).ok())
                .map(|root| root.native_text().to_string())
                .collect();
            return (
                StatusCode::OK,
                Json(json!({
                    "result": {
                        "protocol": "hanafubuki-agent-host/1",
                        "owner": entry.owner,
                        "dataDir": entry.data_root.to_string_lossy(),
                        "workspaceRoots": roots,
                        "platform": std::env::consts::OS,
                        "arch": std::env::consts::ARCH,
                    }
                })),
            );
        }
        "settings.get" => {
            return (
                StatusCode::OK,
                Json(json!({ "result": Value::Object(entry.settings) })),
            );
        }
        _ => {}
    }
    let Some(rpc) = state.rpc.as_ref() else {
        return (
            StatusCode::NOT_IMPLEMENTED,
            Json(json!({ "error": "host RPC bridge is unavailable" })),
        );
    };
    match rpc.call(&entry.owner, &body.method, body.params).await {
        Ok(result) => (StatusCode::OK, Json(json!({ "result": result }))),
        Err(error) => (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))),
    }
}

#[derive(Deserialize)]
struct EventsQuery {
    #[serde(default)]
    token: Option<String>,
}

async fn get_events(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    Query(query): Query<EventsQuery>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    if state
        .authenticate(&headers, query.token.as_deref())
        .is_none()
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    }
    let rx = state.events.subscribe();
    ws.on_upgrade(move |socket| serve_events_ws(socket, rx))
        .into_response()
}

async fn serve_events_ws(mut socket: WebSocket, mut rx: broadcast::Receiver<Value>) {
    loop {
        tokio::select! {
            event = rx.recv() => match event {
                Ok(payload) => {
                    if let Ok(text) = serde_json::to_string(&payload) {
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            incoming = socket.next() => match incoming {
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(Message::Ping(data))) => {
                    if socket.send(Message::Pong(data)).await.is_err() {
                        break;
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(_)) => break,
            }
        }
    }
}

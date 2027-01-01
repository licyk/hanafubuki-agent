//! End-to-end integration tests for v2 local HTTP/WS extensions, Host Bridge
//! RPC, live status widgets, log capture, and hot settings updates.

use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hanafubuki_agent_contracts::extensions::{StatusWidgetRegistry, UserActionRegistry};
use hanafubuki_agent_contracts::{
    ApprovalRuleRegistry, ContextRegistry, ContextRendererRegistry, ContinuationHookRegistry,
    ObserverRegistry, PluginFaults, PromptContributorRegistry, ToolLifecycleHookRegistry,
    ToolPresenterRegistry, ToolSourceRegistry,
};
use hanafubuki_agent_foundation::background_worker::BackgroundWorkerGroup;
use hanafubuki_agent_host::RestartPolicy;
use hanafubuki_agent_packages::{
    GuestState, HttpRuntime, PackageContributes, PackagePermissions, PackageRuntime, PluginId,
    RuntimeKind, SandboxMode,
};
use hanafubuki_agent_plugin_packages::{
    BridgeFuture, GuestHost, GuestHostInputs, GuestPackage, GuestSettingsPort, HostBridgePort,
};
use hanafubuki_agent_process::executor::ExecutorManager;
use hanafubuki_agent_process::process_groups::ProcessOwnerGroup;
use hanafubuki_agent_sandbox::Sandbox;
use hanafubuki_agent_workspace_fs::{WorkspaceFsPolicy, WorkspaceFsService};
use kardia_core::{Context, PluginDef, Service};
use serde_json::{json, Map, Value};

struct NoopSettings;
impl GuestSettingsPort for NoopSettings {
    fn set_enabled(&self, _id: &str, _enabled: bool) {}
}

struct EchoBridge;
impl HostBridgePort for EchoBridge {
    fn call<'a>(&'a self, plugin_id: &'a str, method: &'a str, params: Value) -> BridgeFuture<'a> {
        let plugin_id = plugin_id.to_string();
        let method = method.to_string();
        Box::pin(async move {
            Ok(json!({
                "plugin": plugin_id,
                "method": method,
                "params": params,
            }))
        })
    }
}

const PY_SERVER: &str = r#"
import json, os, sys, threading, urllib.request
from http.server import BaseHTTPRequestHandler, HTTPServer

PORT = int(os.environ["HANAFUBUKI_AGENT_EXT_PORT"])
HOST_URL = os.environ["HANAFUBUKI_AGENT_HOST_URL"]
TOKEN = os.environ["HANAFUBUKI_AGENT_HOST_TOKEN"]

def host_post(path, payload):
    req = urllib.request.Request(
        HOST_URL + path,
        data=json.dumps(payload).encode("utf-8"),
        headers={
            "Authorization": "Bearer " + TOKEN,
            "Content-Type": "application/json",
        },
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=5) as resp:
        return json.loads(resp.read().decode("utf-8"))

# Exercise Host Bridge RPC + live StatusWidget upsert on startup.
rpc_reply = host_post("/v1/rpc", {"method": "custom.ping", "params": {"hello": "world"}})
host_post("/v1/status/update", {
    "id": "ping",
    "label": "Ext",
    "text": rpc_reply["result"]["params"]["hello"],
    "tone": "success",
})
print("EXT_STDOUT_BOOT_OK", flush=True)

class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass

    def do_GET(self):
        if self.path == "/health":
            body = json.dumps({"ok": True, "protocol": "hanafubuki-agent-ext/2"}).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_response(404)
            self.end_headers()

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        _ = self.rfile.read(length)
        if self.path == "/v2/shutdown":
            body = b'{"ok":true}'
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            threading.Thread(target=self.server.shutdown, daemon=True).start()
        else:
            self.send_response(404)
            self.end_headers()

HTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_python_extension_boots_calls_host_bridge_and_hot_updates_settings() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let pkg_root = dir.path().join("packages/demo-http");
    let data_root = dir.path().join("data/demo-http");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&pkg_root).unwrap();
    fs::create_dir_all(&data_root).unwrap();
    fs::write(pkg_root.join("main.py"), PY_SERVER).unwrap();

    let group = ProcessOwnerGroup::new();
    let executor = ExecutorManager::new(Default::default()).owned_by(group.clone());
    let roots = vec![workspace.clone()];
    let host = GuestHost::unconfined(
        GuestHostInputs {
            executor: executor.clone(),
            sandbox: Sandbox::unavailable("test"),
            settings: Arc::new(NoopSettings),
            workspace: Arc::new(move || roots.clone()),
            files: WorkspaceFsService::new(
                WorkspaceFsPolicy::new(vec![workspace.clone()], Vec::new()).unwrap(),
            ),
            agent: None,
            host_bridge: Some(Arc::new(EchoBridge)),
            restart_policy: RestartPolicy::default(),
            call_timeout: Duration::from_secs(10),
            workers: BackgroundWorkerGroup::contained(),
        },
        Vec::new(),
    );

    let root = Context::new();
    let status_widgets = Arc::new(StatusWidgetRegistry::default());
    let widgets_for_plugin = status_widgets.clone();
    let services = PluginDef::new(move |ctx: Context, _| {
        let widgets = widgets_for_plugin.clone();
        async move {
            ctx.provide(UserActionRegistry::default())?;
            ctx.provide_arc(widgets)?;
            ctx.provide(ApprovalRuleRegistry::default())?;
            ctx.provide(PluginFaults::default())?;
            ctx.provide(ToolSourceRegistry::default())?;
            ctx.provide(ToolPresenterRegistry::default())?;
            ctx.provide(ContextRegistry::default())?;
            ctx.provide(ContextRendererRegistry::default())?;
            ctx.provide(PromptContributorRegistry::default())?;
            ctx.provide(ToolLifecycleHookRegistry::default())?;
            ctx.provide(ContinuationHookRegistry::default())?;
            ctx.provide(ObserverRegistry::default())?;
            Ok(())
        }
    })
    .provides([
        UserActionRegistry::NAME,
        StatusWidgetRegistry::NAME,
        ApprovalRuleRegistry::NAME,
        PluginFaults::NAME,
        ToolSourceRegistry::NAME,
        ToolPresenterRegistry::NAME,
        ContextRegistry::NAME,
        ContextRendererRegistry::NAME,
        PromptContributorRegistry::NAME,
        ToolLifecycleHookRegistry::NAME,
        ContinuationHookRegistry::NAME,
        ObserverRegistry::NAME,
    ]);
    root.plugin_def(&services, Value::Null)
        .unwrap()
        .settled()
        .await
        .unwrap();
    let plugin = root.plugin_def(&host.plugin(), Value::Null).unwrap();
    plugin.settled().await.unwrap();

    let mut pkg = GuestPackage {
        id: PluginId::new("demo-http", "local").unwrap(),
        version: "0.1.0".into(),
        root: pkg_root,
        data_root,
        name: "demo-http".into(),
        runtime: Some(PackageRuntime::Http(HttpRuntime {
            kind: RuntimeKind::Python,
            entry: Some("./main.py".into()),
            command: Vec::new(),
            platforms: BTreeMap::new(),
            requirements: None,
            python: None,
            cwd: None,
            env: BTreeMap::new(),
            sandbox: SandboxMode::None,
        })),
        permissions: PackagePermissions::default(),
        granted: None,
        content_hash: None,
        linked: true,
        contributes: PackageContributes::default(),
        settings: Map::new(),
        enabled: true,
    };
    let id = pkg.id.key();
    host.apply(vec![pkg.clone()]).await;

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut changes = host.changes();
    let status = loop {
        if let Some(status) = host.status(&id) {
            if status.state == GuestState::Running {
                break status;
            }
            if status.state == GuestState::Failed {
                panic!("HTTP extension failed to start: {status:?}");
            }
        }
        assert!(Instant::now() < deadline, "timed out waiting for Running");
        let _ = tokio::time::timeout(Duration::from_millis(200), changes.changed()).await;
    };
    let first_pid = status.process_id.expect("running pid");
    assert!(
        host.logs(&id)
            .unwrap_or_default()
            .contains("EXT_STDOUT_BOOT_OK"),
        "logs: {:?}",
        host.logs(&id)
    );
    let widgets = status_widgets.catalog();
    assert_eq!(widgets.widgets.len(), 1);
    assert_eq!(widgets.widgets[0].owner, id);
    assert_eq!(widgets.widgets[0].id, "ping");
    assert_eq!(widgets.widgets[0].text, "world");

    // Hot settings update must NOT restart the process.
    pkg.settings.insert("mode".into(), json!("fast"));
    host.apply(vec![pkg]).await;
    let after = host.status(&id).unwrap();
    assert_eq!(after.state, GuestState::Running);
    assert_eq!(after.process_id, Some(first_pid));

    // Disabling stops the extension and clears its status widgets.
    host.apply(Vec::new()).await;
    assert!(status_widgets.catalog().widgets.is_empty());

    let _ = plugin.dispose().await;
}

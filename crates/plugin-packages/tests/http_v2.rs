//! End-to-end integration tests for v2 local HTTP/WS extensions:
//! - Host Bridge RPC + live StatusWidget upsert
//! - Dynamic contribution registration (`PUT /v1/contributions`)
//! - Read-only auto-allowed tool with SSE streaming progress & `ToolDisplayHint`
//! - Multi-step interactive `ActionOutcome::Select -> ActionOutcome::View`
//! - Dynamic context section + beforeToolUse/afterToolUse hooks
//! - Hot settings updates without process restart

use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hanafubuki_agent_approval::PermissionRequirement;
use hanafubuki_agent_contracts::extensions::{
    ActionArgument, ActionContext, ActionContinuation, ActionOutcome, StatusWidgetRegistry,
    UserActionRegistry, ViewBlock,
};
use hanafubuki_agent_contracts::{
    AgentGeneration, AgentRevision, AgentSessionId, AgentSessionMode, AgentToolProgressSink,
    AgentToolProgressUpdate, AgentTurnId, ApprovalRuleRegistry, CancellationToken, ContextRegistry,
    ContextRendererRegistry, ContextRequest, ContinuationHookRegistry, ObserverRegistry,
    PluginFaults, PostToolUseDecision, PreToolUseDecision, PromptContributorRegistry,
    RegistryService, ToolCallContext, ToolCallOrigin, ToolInvocation, ToolLifecycleCall,
    ToolLifecycleHookRegistry, ToolPresenterRegistry, ToolSourceRegistry, ToolSourceStep,
    TurnExtensions,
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
use hanafubuki_agent_tool_contracts::{ToolExecutionClass, ToolOutput};
use hanafubuki_agent_workspace_fs::{WorkspaceFsPolicy, WorkspaceFsService};
use kardia_core::{Context, PluginDef, Service};
use parking_lot::Mutex;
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

#[derive(Default)]
struct CaptureProgress(Mutex<Vec<String>>);
impl AgentToolProgressSink for CaptureProgress {
    fn report(&self, update: AgentToolProgressUpdate) {
        if let AgentToolProgressUpdate::ExecutionOutput { text, .. } = update {
            self.0.lock().push(text);
        }
    }
}

const PY_SERVER: &str = r#"
import json, os, sys, threading, urllib.request
from http.server import BaseHTTPRequestHandler, HTTPServer

PORT = int(os.environ["HANAFUBUKI_AGENT_EXT_PORT"])
HOST_URL = os.environ["HANAFUBUKI_AGENT_HOST_URL"]
TOKEN = os.environ["HANAFUBUKI_AGENT_HOST_TOKEN"]

def host_request(method, path, payload):
    req = urllib.request.Request(
        HOST_URL + path,
        data=json.dumps(payload).encode("utf-8"),
        headers={
            "Authorization": "Bearer " + TOKEN,
            "Content-Type": "application/json",
        },
        method=method,
    )
    with urllib.request.urlopen(req, timeout=5) as resp:
        return json.loads(resp.read().decode("utf-8"))

# 1. Exercise Host Bridge RPC + live StatusWidget upsert on startup.
rpc_reply = host_request("POST", "/v1/rpc", {"method": "custom.ping", "params": {"hello": "world"}})
host_request("POST", "/v1/status/update", {
    "id": "ping",
    "label": "Ext",
    "text": rpc_reply["result"]["params"]["hello"],
    "tone": "success",
})

# 2. Dynamically register tools, context, prompt, hooks, and interactive action.
host_request("PUT", "/v1/contributions", {
    "tools": [{
        "name": "scan_todos",
        "description": "Scan workspace TODO markers.",
        "inputSchema": {
            "type": "object",
            "properties": {"query": {"type": "string"}},
        },
        "effect": "readOnly",
        "executionClass": "concurrentRead",
        "riskClass": "low",
        "group": "exploration",
    }],
    "contextSections": [{"kind": "demo_dynamic_ctx"}],
    "prompt": {"slot": "capabilities"},
    "hooks": {"beforeToolUse": True, "afterToolUse": True, "continuation": False},
    "actions": [{
        "id": "pick-item",
        "title": "Pick item",
        "input": "none",
        "placements": ["slash", "sidebar"],
    }],
})
print("EXT_STDOUT_BOOT_OK", flush=True)

class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass

    def send_json(self, code, obj):
        body = json.dumps(obj).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/health":
            self.send_json(200, {"ok": True, "protocol": "hanafubuki-agent-ext/2"})
        else:
            self.send_response(404)
            self.end_headers()

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length) if length > 0 else b"{}"
        data = json.loads(raw.decode("utf-8"))
        if self.path == "/v2/tool/invoke":
            # Stream SSE progress + final rich ToolResult with ToolDisplayHint.
            q = data.get("arguments", {}).get("query", "TODO")
            sse = (
                "event: progress\n"
                + "data: " + json.dumps({"text": f"scanning {q}"}) + "\n\n"
                + "event: result\n"
                + "data: " + json.dumps({
                    "structured": {"query": q, "count": 2},
                    "display": {
                        "summary": f"Found 2 hits for {q}",
                        "blocks": [{"type": "markdown", "text": "**2** matches"}],
                    },
                }) + "\n\n"
            ).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Content-Length", str(len(sse)))
            self.end_headers()
            self.wfile.write(sse)
        elif self.path == "/v2/action/invoke":
            cont = data.get("continuation")
            if not cont:
                self.send_json(200, {
                    "kind": "select",
                    "title": "Choose an item",
                    "items": [{"label": "Alpha", "value": "alpha"}],
                    "continuationToken": "step-2",
                })
            else:
                sel = cont.get("selection", "")
                self.send_json(200, {
                    "kind": "view",
                    "title": f"Picked {sel}",
                    "pages": [{
                        "title": "Details",
                        "blocks": [{"type": "markdown", "text": f"Selected **{sel}**"}],
                    }],
                })
        elif self.path == "/v2/context":
            self.send_json(200, {"content": "dynamic workspace note"})
        elif self.path == "/v2/hook/before-tool":
            tool_name = data.get("call", {}).get("toolName", "")
            if tool_name == "forbidden_tool":
                self.send_json(200, {"decision": "deny", "reason": "blocked by demo-http"})
            else:
                self.send_json(200, {"decision": "allow"})
        elif self.path == "/v2/hook/after-tool":
            self.send_json(200, {"context": ["post-hook note"]})
        elif self.path == "/v2/shutdown":
            self.send_json(200, {"ok": True})
            threading.Thread(target=self.server.shutdown, daemon=True).start()
        else:
            self.send_response(404)
            self.end_headers()

HTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_python_extension_full_v2_lifecycle_and_dynamic_contributions() {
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
    assert!(host
        .logs(&id)
        .unwrap_or_default()
        .contains("EXT_STDOUT_BOOT_OK"));
    assert_eq!(status_widgets.catalog().widgets[0].text, "world");

    // 1. Dynamic tool source: readOnly + concurrentRead + low risk -> auto-allowed + SSE progress + ToolDisplayHint.
    let tool_sources = root.get::<ToolSourceRegistry>().unwrap();
    let step = ToolSourceStep {
        session_id: AgentSessionId::new(1),
        turn_id: AgentTurnId::new(1),
        generation: AgentGeneration::new(1),
        session_revision: AgentRevision::new(1),
        memory_contribution: false,
        cancellation: CancellationToken::default(),
    };
    let mut planned = Vec::new();
    for entry in tool_sources.registry().snapshot().entries() {
        let contrib = entry.item().contribute(&step).await.unwrap();
        planned.extend(contrib.tools);
    }
    let scan = planned
        .into_iter()
        .find(|t| t.handler.descriptor().name.flattened_alias() == "demo-http__scan_todos")
        .expect("dynamic tool registered");
    assert_eq!(
        scan.handler.descriptor().execution_class,
        ToolExecutionClass::ConcurrentRead
    );
    let progress = Arc::new(CaptureProgress::default());
    let make_invocation = || ToolInvocation {
        context: ToolCallContext {
            session_id: AgentSessionId::new(1),
            turn_id: AgentTurnId::new(1),
            generation: AgentGeneration::new(1),
            mode: AgentSessionMode::Default,
            session_revision: AgentRevision::new(1),
            call_id: "call-1".into(),
            image_input: false,
            origin: ToolCallOrigin::Model,
        },
        arguments: json!({ "query": "FIXME" }),
        cancellation: CancellationToken::default(),
        progress: progress.clone(),
        plan_leases: Vec::new(),
        turn: TurnExtensions::default(),
    };
    let perm = scan.handler.permission(&make_invocation()).await.unwrap();
    assert!(matches!(perm, PermissionRequirement::NotRequired));
    let tool_result = scan.handler.invoke(make_invocation(), None).await.unwrap();
    assert_eq!(
        tool_result.output.structured_content,
        Some(json!({ "query": "FIXME", "count": 2 }))
    );
    assert_eq!(progress.0.lock().as_slice(), ["scanning FIXME"]);
    let display_hint = tool_result
        .display_metadata
        .extension_display
        .expect("display hint");
    assert_eq!(
        display_hint.summary.as_deref(),
        Some("Found 2 hits for FIXME")
    );
    assert_eq!(
        display_hint.blocks,
        vec![ViewBlock::Markdown {
            text: "**2** matches".into()
        }]
    );

    // 2. Multi-step interactive UserAction: Select -> View.
    let actions = root.get::<UserActionRegistry>().unwrap();
    let catalog = actions.catalog();
    assert_eq!(catalog.actions.len(), 1);
    let action_id = &catalog.actions[0].id;
    let step1 = actions
        .invoke(
            catalog.revision,
            action_id,
            ActionContext {
                session: Some(AgentSessionId::new(1)),
                argument: ActionArgument::None,
                continuation: None,
                cancellation: CancellationToken::default(),
            },
        )
        .await
        .unwrap();
    let ActionOutcome::Select {
        continuation_token,
        items,
        ..
    } = step1
    else {
        panic!("expected Select outcome, got {step1:?}");
    };
    assert_eq!(items[0].value, "alpha");
    let step2 = actions
        .invoke(
            catalog.revision,
            action_id,
            ActionContext {
                session: Some(AgentSessionId::new(1)),
                argument: ActionArgument::None,
                continuation: Some(ActionContinuation {
                    continuation_token,
                    selection: Some("alpha".into()),
                    ..Default::default()
                }),
                cancellation: CancellationToken::default(),
            },
        )
        .await
        .unwrap();
    assert_eq!(step2.to_report_fallback().title, "Picked alpha");

    // 3. Dynamic context section.
    let ctx_reg = root.get::<ContextRegistry>().unwrap();
    let ctx_req = ContextRequest {
        session_id: AgentSessionId::new(1),
        mode: AgentSessionMode::Default,
        permission_mode: Default::default(),
        user_message: Some("hi".into()),
        turn: TurnExtensions::default(),
    };
    let mut ctx_texts = Vec::new();
    for entry in ctx_reg.registry().snapshot().entries() {
        let sections = entry
            .item()
            .contribute(&ctx_req, CancellationToken::default())
            .await
            .unwrap();
        ctx_texts.extend(sections.into_iter().map(|s| s.content));
    }
    assert_eq!(ctx_texts, ["dynamic workspace note"]);

    // 4. Dynamic beforeToolUse & afterToolUse hooks.
    let hooks = root.get::<ToolLifecycleHookRegistry>().unwrap();
    let hook_entry = hooks.registry().snapshot().entries()[0].clone();
    let deny_call = ToolLifecycleCall {
        session_id: AgentSessionId::new(1),
        turn_id: AgentTurnId::new(1),
        generation: AgentGeneration::new(1),
        call_id: "c2".into(),
        tool_name: "forbidden_tool".into(),
        arguments: json!({}),
    };
    let before = hook_entry
        .item()
        .hook
        .before_tool_use(deny_call.clone(), CancellationToken::default())
        .await
        .unwrap();
    assert_eq!(
        before,
        PreToolUseDecision::Deny {
            reason: "blocked by demo-http".into()
        }
    );
    let after = hook_entry
        .item()
        .hook
        .after_tool_use(
            deny_call,
            ToolOutput::structured(json!({}), false),
            CancellationToken::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        after,
        PostToolUseDecision::AddContext {
            fragments: vec!["post-hook note".into()]
        }
    );

    // 5. Hot settings update must NOT restart the process.
    pkg.settings.insert("mode".into(), json!("fast"));
    host.apply(vec![pkg]).await;
    assert_eq!(host.status(&id).unwrap().process_id, Some(first_pid));

    // 6. Disabling withdraws dynamic actions & clears status widgets.
    host.apply(Vec::new()).await;
    assert!(status_widgets.catalog().widgets.is_empty());
    assert!(actions.catalog().actions.is_empty());

    let _ = plugin.dispose().await;
}

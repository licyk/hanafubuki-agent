# TUI 解耦：阶段 1–3 的设计

`docs/tui-decoupling.md` 记录了问题与顺序。本文档给每个未完成阶段一个可以照着写的设计，并在每节标出 Codex 里的对应做法。

阶段 4（TUI 与 server 分成两个进程）不在本文档范围内。

## 现状数字（写方案时实测）

- `crates/app-server-protocol/src/method.rs`：67 个方法
- `crates/tui/src/agent_bridge/backend/mod.rs`：49 个 trait 方法
- `Local` 与 `Remote` 各 49 个实现：**98 个函数体**，其中绝大多数是"调一次、解一次码、换个 id"

这 98 个函数体就是阶段 1 要消掉的东西。

---

## 阶段 1：一份请求定义，两个传输

### Codex 的做法

`app-server-protocol/src/protocol/common.rs:236` 用一个宏同时生成三样东西：

```rust
pub enum ClientRequest {
    CreateThread { request_id: RequestId, params: CreateThreadParams },
    ...
}
```

宏的每个条目声明 `变体 => "线上方法名" { params: T, response: R, serialization: scope }`。于是**方法名、参数类型、响应类型、串行化范围**只有一处，客户端与服务端都从这一份生成。`app-server-client` 只需要 `enum AppServerClient { Cloud, InProcess, Remote }`，因为请求是同一个类型。

关键是它没有"客户端 trait"。客户端只认 `ClientRequest`。

### 本仓库的对应设计

现在的 `AgentBackend` 是一个 49 方法的 trait，两端各实现一遍。改成**一个请求枚举 + 一个 call**：

```rust
// crates/tui/src/agent_bridge/backend/call.rs

/// 一个请求：它的线上方法名、参数、以及答复的类型。一处定义。
pub(crate) trait BackendCall: Send {
    type Answer: Send + 'static;
    /// `app-server-protocol::method` 里的那个名字。
    const METHOD: &'static str;
    fn params(&self) -> serde_json::Value;
}

/// `session/snapshot`。
pub(crate) struct ReadSnapshot {
    pub session: AgentSessionId,
}
impl BackendCall for ReadSnapshot {
    type Answer = AgentSessionRuntimeSnapshot;
    const METHOD: &'static str = method::METHOD_SESSION_SNAPSHOT;
    fn params(&self) -> serde_json::Value {
        serde_json::json!({ "sessionId": self.session.value() })
    }
}
```

`trait AgentBackend` 缩到三个方法。用泛型而非 `dyn BackendCall`，因为答复类型随请求而变：

```rust
pub(crate) trait AgentBackend: Send + Sync {
    fn is_remote(&self) -> bool;
    fn label(&self) -> String;
    fn call<C: BackendCall>(&self, call: C) -> BackendFuture<'_, C::Answer>;
}
```

一个结构体一个请求，`METHOD` 是常量——所以"协议里有哪些方法、谁用了它们"可以机械核对（见下）。`params()` 只服务 `Remote`；`Local` 直接读字段，不编码。带 `sink` 之类的非序列化参数时，`params()` 不包含它，`Remote` 从字段自己取。

代价与收益：

| | 现在 | 之后 |
| --- | --- | --- |
| 函数体 | 98 | 2 个泛型 `call` + 49 个请求类型 |
| 加一个能力 | 写两份实现 | 加一个类型 + 两个 `call` 分支；漏了任一端就编译失败 |
| 与协议核对 | 靠人读 | 每个 `BackendCall::METHOD` 与 `method.rs` 双向核对，可写检查 |

**为什么不直接用 `app-server-protocol` 的 `Frame`**：`sink: Arc<dyn AgentEventSink>` 这类参数不可序列化，而 `Local` 需要它们。变体携带 Rust 类型，`Remote` 自己决定怎么编码。这正是 Codex 让 `ClientRequest` 带原生类型（而非 `serde_json::Value`）的原因。

### 落地步骤

1. 建 `backend/call.rs`，把 49 个方法逐一变成变体。**一次一块**（会话、设置、管理面、历史、文件、goal、审批），每块编译过即提交。
2. `Local` 与 `Remote` 各留一个 `call`，内部 `match` 完所有变体。这期间旧方法保留为 `call` 的薄包装，调用点不动。
3. 调用点改成 `backend.call(ReadSnapshotCall { .. })`。
4. 删掉旧 trait 方法。

第 2 步之前代码量会短暂上升（两份 match），这是有意的：它让"哪一端漏了"变成编译错误，而不是运行时才发现。

### 检查

新增 `cargo xtask check-protocol-coverage`：`crates/app-server-protocol/src/method.rs` 的每个 `pub const METHOD_*` 必须出现在 `backend/call.rs` 的某个变体的 `wire()` 里，反之亦然。这是机械的，不靠 review。

---

## 阶段 2：`Local` 也走协议

### Codex 的做法

`app-server-client/src/lib.rs:284`：

```rust
pub enum AppServerClient {
    Cloud(CloudClient),
    InProcess(InProcessAppServerClient),
    Remote(RemoteAppServerClient),
}
```

`InProcessAppServerClient` 不发 IPC，但它发的是**同一个 `ClientRequest`**，收到的也是同一个 `ServerNotification`。它内部起一个 facade worker task，把请求交给进程内的 server 实现。所以"进程内"只是传输不同，语义完全相同。

### 本仓库的对应设计

基础设施已经有了：

| 已有 | 位置 |
| --- | --- |
| 不读写的 carrier | `crates/app-server/src/transport/memory.rs`（注释就写着"给把 server 嵌进自己进程的宿主用"） |
| 一个连接的 server | `AppServer::new(agent, options)` + `serve(carrier)` |
| 协议客户端 | `RemoteAgentService`（`crates/plugin-remote`） |

所以阶段 2 不是"写一个新客户端"，而是**让 `RemoteAgentService` 的传输可以是一条内存通道**。

```rust
// crates/plugin-remote/src/service/mod.rs
pub enum Endpoint {
    /// 拨一个 WebSocket（今天的 `direct`/`tunnel`/`relay`）。
    WebSocket(RemoteConfig),
    /// 交给同进程内的 server，帧走在内存通道上。
    InProcess(std::sync::Arc<tokio::sync::Mutex<AppServer>>),
}
```

`connection.rs` 已经按"读一帧、写一帧"工作（`LineDecoder` + `sink`），把它的 `WebSocketStream` 换成一个 `FrameStream` trait 即可：

```rust
pub(crate) trait FrameStream: Send {
    async fn next(&mut self) -> Result<Option<Frame>, String>;
    async fn send(&mut self, frame: Frame) -> Result<(), String>;
}
```

`WebSocket` 与 `InProcess`（包 `memory::carrier()` 的两端）各实现它。协议、编解码、审批路由全部不动。

### 为什么值得做

今天 `Local` 与 `Remote` 是两段代码。上一轮已经因此吃了两次亏：`/new` 在本机好、在远端崩；`/role` 在本机好、在远端崩。如果 `Local` 也走协议，**这类缺陷在本地测试里就会红**，而不是等到两进程实测。

### 落地步骤

1. 抽 `FrameStream`，`WebSocket` 实现它（行为不变），跑全量测试。
2. 加 `Endpoint::InProcess`，用 `memory::carrier()` 把 `AppServer` 接上。写一个测试：进程内 client 做一次 `create` + `prompt`，断言事件回来。
3. `Local` 的实现换成"进程内 `RemoteAgentService`"。此时 `backend/local.rs` 只剩构造。
4. 两进程实测一遍，确认没有回归。

第 3 步之后 `Local` 这个名字就不准确了，改叫 `InProcess`，与 Codex 一致。

### 风险

- **延迟**：多一次编码/解码。今天 `Local` 是直调，`prompt` 的往返是函数调用。加了协议后每个调用多一次 serde。实测后若界面卡顿，可给 `Local` 的 `call` 留一条"直接调 facade、跳过帧"的快路径——但那是优化，不是默认。
- **`sink` 传递**：`submit_turn` 带 `Arc<dyn AgentEventSink>`。进程内传输里它可以原样交给 server，不必序列化。这与 Codex 的 `InProcess` 一致（它也传闭包）。
- **审批回调**：`RemoteAgentService` 需要 `decider`/`answerer`。进程内同样要，`rejecting` 今天就是为此存在。

---

## 阶段 3：剩下的 `self.agent` 归零

`docs/tui-decoupling.md` 已列清单，这里给每一项的具体做法。

### 3a. `side.rs`：`events_since`

侧边会话的补读。协议已有 `session/events`（带 `fromSequence`），backend 今天没有对应方法。加 `EventsFrom { session, after }`，`Local` 直调、`Remote` 走协议。

### 3b. `subagents.rs`：`navigation_root`

它沿父链找根会话，用的是 `AgentHandle::snapshot`。改成走 `ReadSnapshot` 循环：每次读一个快照、取 `parent_session_id`，直到没有父。对端同样适用，因为父链是会话自己的属性。

### 3c. `tasks.rs` / `status.rs`：`background_status`

**保持本地**。对端的后台工作归对端，状态行在远端不报它（`6b0ee7c1` 已如此，站点文档写明）。

但有一处要修：`/tasks` 的视图（`tasks.rs:80`）用 `agent.background_status(child.session_id).ok()` 取每个子代理持有的工作，`.ok()` 把失败吞成 `None`，于是远端每个子代理都显示"没有工作"，看起来像"确实没有"，而不是"这个界面看不到"。应改成：远端时该栏显示"on the peer"，本地读失败时显示"could not be read"。都是文案，但一个是撒谎，一个是说实话。

---

### 3e. `sidebar_files.rs`：`fs/watch`

今天的形状是回调：`watch_workspace_document(session, path, changed: impl Fn() + Send + 'static) -> AgentWorkspaceWatch`（`crates/agent/src/workspace_browser.rs:112`），`AgentWorkspaceWatch` 只是持有 `notify::RecommendedWatcher` 让它活着。回调不可序列化，所以这条路径天然只在本机成立。

Codex 的对应设计把方向反过来（`app-server-protocol/src/protocol/v2/fs.rs:191`）：

| 消息 | 载荷 |
| --- | --- |
| `fs/watch` | `watchId`（**客户端**给），`path` → 规范化的 `path` |
| `fs/unwatch` | `watchId` → — |
| `fs/changed`（通知） | `watchId`，`changedPaths` |

`watchId` 由客户端提供，并且被做成串行化范围（`ClientRequestSerializationScope::FsWatch`，`common.rs:140`），所以同一 watch 上的通知有序。客户端不需要回调——它订阅通知。

本仓库照此设计：

```text
fs/watch   { sessionId?, path, watchId }  → { path }
fs/unwatch { watchId }                     → —
通知 fs/changed { watchId, changedPaths }
```

服务端把 `watchId → AgentWorkspaceWatch` 存在连接上（与 `AppServer` 已有的 `sessions`、`pending` 同一处），通知走 `outbound`。连接结束时 `AppServer` 掉落，watcher 随之释放——不需要单独的清理逻辑，因为 `AgentWorkspaceWatch` 就是靠被持有而存活的。

客户端侧要加的是通知分发：`connection.rs` 的读循环已按方法名分发 `session.event`/`session.status`/`server.shutdown`，再加一条 `fs.changed`，转成界面已有的 `FileUpdate::Changed`。

不做的事：不做"跨连接的永久订阅"。连接断了 watch 就没了，界面重连后重新 watch——与 Codex 一致，也避免服务端为断开的客户端留资源。

### 3d. `preview_patch` / `present_tool_call` / `tool_display`

这三项**保持本地**，理由已经写在站点文档：它们是渲染决定，不是 Agent 状态。但对端给出的工具参数要走协议（`history/transcript` 已带），本机只负责画。需要在文档里明确一句："工具行由本机渲染器画，参数来自对端"，避免下次又有人来问。

## 顺序与判据

| 步骤 | 改动量 | 判据 |
| --- | --- | --- |
| 3a `events_since` | 小 | 侧边会话在远端能补读 |
| 3b `navigation_root` | 小 | 远端子代理的父链正确 |
| 3c `/tasks` 文案 | 极小 | 远端不再把"看不到"说成"没有" |
| 3e `fs/watch` | 中 | 远端侧边栏随对端文件变化刷新 |
| 阶段 1 | 大 | 98 个函数体 → 2 个 `call`；`check-protocol-coverage` 通过 |
| 阶段 2 | 大 | `Local` 只构造；删掉 `backend/local.rs` 的全部业务代码 |

阶段 1 必须在阶段 2 之前：没有统一的请求类型，进程内客户端就无从下手。

阶段 3 的三项小改动不依赖阶段 1/2，可以先做完，减少后面重构要动的地方。

## 验证（每一步）

- `cargo fmt --all --check`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`cargo xtask check`
- `cargo test -p hanafubuki-agent-tui --all-features`
- 两进程实测：服务端 `app-server --transport websocket`，客户端 TUI 用 `/remote` 连
- 阶段 2 完成后额外做一次**同进程**实测：不给 `--remote`，本地直接运行，确认 `InProcess` 路径下每个命令都正常

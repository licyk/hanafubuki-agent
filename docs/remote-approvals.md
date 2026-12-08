# 远端会话的审批与提问：让 CLI、TUI、内嵌模式都能用

## 一、问题

`/remote` 驱动对端时，对端的审批请求**永远不会到达人**。

确认过的现状：

1. 客户端在 `initialize` 里声明 `approvalRequests: true`
   （`crates/plugin-remote/src/config.rs:169` 的默认值），
   对端据此认为「可以问这个客户端」。
2. 对端真的会问：`crates/app-server/src/sink.rs:137` 的 `ask_approval`
   把内核的审批请求转成 `approval/request` 帧发给客户端。
3. 客户端收到后在读循环里同步决策：
   `crates/plugin-remote/src/connection.rs:501` 的 `let decision = decider.decide(&request);`
4. **CLI 与 TUI 都没有替换内建的决策器。**
   `crates/cli/`、`crates/tui/` 里除 `remote.rs` 调用 `remote_agent()` 外，
   没有任何地方引用 `remote_plugin`、`ApprovalDecider`、`QuestionAnswerer`。
   因此走的是 `crates/agent/src/host/manifest.rs:158` 的内建行
   `remote_plugin_rejecting()`。
5. `RejectAll::decide`（`crates/plugin-remote/src/event.rs:98`）永远返回
   `ApprovalDecision::Deny`。

**人看到的现象**：在 TUI 里 `/remote` 驱动对端，对端要跑需要审批的命令时，
界面不出现任何审批浮层；那个请求在后台被自动否决，工具失败，
而人不知道曾有过一次审批。

提问同理：`user_questions` 默认 `false`（`config.rs:172`），
所以对端连问都不问——处于「不问、也不答」的状态。

现有测试已经把这条路径的现状固定下来了，改它要一并更新：

- `crates/plugin-remote/tests/connection.rs:99`
  `an_approval_without_a_decider_is_rejected` 断言答案是 `"deny"`。
- `crates/agent/tests/remote_service.rs` 覆盖门面拿服务与被禁用时的原因。

## 二、目标

三种使用方式都能让**人**决定对端的审批，并回答对端的问题：

| 使用方式 | 期望行为 |
| --- | --- |
| CLI（`exec`、`remote` 子命令） | 无交互终端时按策略拒绝/接受，并把「被拒绝」如实报告；交互终端时报出来 |
| TUI（`/remote`） | 复用已有的审批浮层，人按键选择，选择回送对端 |
| 内嵌模式（宿主） | 宿主提供自己的决策器；不提供时保持「默认拒绝」 |

## 三、必须先解决的约束：`decide` 是同步的

`ApprovalDecider` 的签名（`crates/plugin-remote/src/event.rs:72`）：

```rust
pub trait ApprovalDecider: Send + Sync {
    /// Called from the connection's read loop, so it must not block for long;
    /// the peer waits for the answer.
    fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision;
}
```

而 `answer_request` 是在读循环里**同步**调用的
（`connection.rs:445`，没有 `tokio::spawn`）。所以：

**如果在 `decide` 里等人按键，整条连接的读循环会停住**——
这期间对端的事件、心跳、以及同一条连接上的其他请求全部卡死。

对比一下 `QuestionAnswerer`（`crates/plugin-remote/src/question.rs`）：

```rust
pub trait QuestionAnswerer: Send + Sync {
    fn answer<'a>(&'a self, request: &'a QuestionRequest) -> AnswerFuture<'a>;
}
```

它返回 future、是异步的，注释明说「让读循环在等待期间继续服务对端，
这正是对端能撤回请求的原因」。**审批应当改成同样的形状。**

### 因此第一项改动：把 `decide` 变成异步

```rust
pub trait ApprovalDecider: Send + Sync {
    fn decide<'a>(&'a self, request: &'a ApprovalRequest) -> DecisionFuture<'a>;
}
```

并把 `connection.rs` 里的 `answer_request` 改成对审批分支 `tokio::spawn`，
让读循环继续跑——与提问的处理方式保持一致。

这不是过度设计：同步签名让「人参与审批」在原理上无法实现，
它是这次改造的**前提**，不是可选项。

## 四、三种使用方式各自的接入

### 4.1 内嵌模式（宿主）

**已经可用，无需改动。** 宿主通过 `AgentHostPorts.plugins`
（`crates/agent/src/service/mod.rs:113`）提供一个同名的 `remote` 行，
顶替内建行：

```rust
// REPLACEABLE_ROWS 只允许替换 "remote"
// crates/agent/src/host/descriptors.rs:546
AgentPluginRow::from_settings(
    Capability,
    remote_plugin(host_decider, host_answerer),
    |settings| settings.options_value(REMOTE_PLUGIN),
)
```

宿主不提供时保持 `remote_plugin_rejecting()`——**默认拒绝不能被削弱**，
这是 `event.rs:92` 注释写明的设计意图（「无人值守的客户端绝不会因为遗漏
而批准操作」）。改造后这一条不变，只是把「能提供异步决策器」这件事
从不可能变成可能。

### 4.2 TUI（`/remote`）

TUI 侧的机制**都已经存在**，缺的是把它们接起来：

- `AgentBridge` 已有 `TurnUpdate::ApprovalRequested(ApprovalRequest)`
  与审批浮层，本地会话走的就是这条。
- 远端 backend 已有 `resolve_approval`
  （`crates/tui/src/agent_bridge/backend/remote/mod.rs:485`），
  把决定发回对端。
- 缺的是：远端会话的审批事件**没有**从 `RemoteEvent` 变成
  `TurnUpdate::ApprovalRequested`。`crates/tui/src/agent_bridge/backend/remote/pump.rs`
  现在只处理 `session.event` 与连接状态，审批帧被 `decide` 吞在插件层。

需要做：

1. pump 侧把 `approval/request` 暴露成事件（见 4.3 的通道设计）。
2. 转成 `TurnUpdate::ApprovalRequested` 送进 app loop，浮层照常弹出。
3. 人的选择经 `resolve_approval` 回送；插件层的 `decide` 在等到它之后返回。

**这里有一处类型转换，不要漏：** 两个 `ApprovalRequest` 是不同的类型。

| 来源 | 类型 | 关键字段 |
| --- | --- | --- |
| 本机会话（`AgentEventKind::ApprovalRequested`） | `crates/approval/src/model.rs:428` 的 `ApprovalRequest` | 已解析的 `action: ApprovalAction` |
| 远端（`crates/plugin-remote/src/event.rs:81`） | 另一个 `ApprovalRequest` | `action: serde_json::Value` |

**好消息：那个 JSON 是完整的，能转回去。** 服务端发它时用的是
`serde_json::to_value(&request.action)`（`crates/app-server/src/sink.rs:158`）——
整个 `ApprovalAction`（含 `kind`、`risk`、`origin`、`summary`、`digest`、
`details`、`sandbox_escalation`）都被序列化了，所以
`serde_json::from_value::<ApprovalAction>` 拿得回来。

**但转换失败时必须拒绝，不能放行**——一个读不懂的审批请求不能变成许可。
这与插件自己的原则一致（`crates/plugin-remote/src/connection.rs:483`
的注释：「An approval this client cannot read is refused, never granted」）。

`request_id` 也要转：远端是一段字符串，浮层要 `ApprovalRequestId`
（`crates/approval/src/model.rs:35` 的 `typed_id!`）——
解析失败同样按拒绝处理。

`/remote` 路径上审批浮层与本地会话的**唯一差别**应当是它标注了
「这是对端的审批」——因为批准的是另一台机器上的命令。

### 4.3 CLI

两条命令的诉求不同：

- **`remote` 子命令**（`crates/cli/src/remote.rs`）：流式事件到 stdout。
  审批应写到 **stderr**（stdout 是给机器的 JSON 事件流，不能被污染，
  这是既有的约束）。非交互时按 `--approval` 之类的开关决定，
  默认拒绝并在 stderr 说明「有一个审批被拒绝，因为没有人能回答」。
- **`exec`**：本地会话，不受本次改动影响。

## 五、通道设计

插件层的决策器需要「把请求交出去，然后等一个决定」。两种做法：

| 做法 | 说明 | 评价 |
| --- | --- | --- |
| A. 决策器持有 `mpsc` 发送端 + `oneshot` 接收端 | 每个请求一个 oneshot，决策器把 `(ApprovalRequest, oneshot::Sender)` 交给宿主，宿主回填 | 与 `QuestionAnswerer` 的语义一致，不需要新协议 |
| B. 决策器持有一个「当前挂起请求」的表，按 `request_id` 匹配 | 需要额外状态与竞态处理 | 更复杂，无额外收益 |

**选 A。** 决策器本身是「把请求转交给真正能回答的人」的适配器，
三种使用方式各自实现自己的适配器：

- TUI：转成 app event，等浮层的选择。
- CLI：非交互直接拒绝；交互则读 stdin。
- 内嵌宿主：由宿主自己实现，或者用现成的 `RejectAll`。

## 六、验收

每一项都要有可执行的证据，不能只靠「代码看起来对」。

1. **单测**：`plugin-remote` 里一个异步决策器返回 `AllowOnce` 时，
   对端收到 `allow_once`；决策器阻塞期间，**同一条连接上的其他帧仍被处理**
   （这条直接证明读循环没有被卡住，是本次改造的核心不变量）。
2. **TUI 实测**：起一个 `app-server`，配置成对命令需要审批；
   在 TUI 里 `/remote` 连过去、让它跑一条需要审批的命令；
   **界面必须弹出审批浮层**，选「允许」后命令真的执行成功，
   选「拒绝」后对端报告被拒。
3. **CLI 实测**：`remote` 子命令同上，审批信息出现在 stderr，
   stdout 的事件流 JSON 不被任何非事件文本污染。
4. **内嵌**：宿主提供异步决策器时同样生效；不提供时仍是拒绝，
   且 `crates/agent/tests/remote_service.rs` 的现有断言不变。
5. **提问**：把 `user_questions` 接上同一条通道（见第七节已定的判据）。

## 七、已决定：能力声明跟着「有没有人回答」走

先说清目标，因为它决定了下面三条：**TUI 连着对端时，审批要弹出来让人按键，
提问也要能问到人——而不是全都拒绝。** 任务要求的是这个，
`RejectAll` 只是「没有人在看」时的兜底。

TUI 侧的三个前提已经都在，缺的只是把远端的请求接到它们上面：

| 能力 | TUI 现状 |
| --- | --- |
| 审批浮层 | 已有（`crates/tui/src/bottom_pane/approval_overlay.rs`） |
| 提问 UI | 已有（`crates/tui/src/bottom_pane/form`、`chatwidget` 的提问处理） |
| 回送对端 | 已有（`backend/remote/mod.rs` 的 `resolve_approval` 与 `resolve_user_input`） |

### 7.1 两条服务端路径的代价不对称（这是判据的来源）

客户端不声明某项能力时，服务端的处理**完全不同**：

```rust
// 审批未声明（crates/app-server/src/sink.rs:143）
if !capabilities.approval_requests {
    self.refuse(session_id, event, request);   // 立刻拒绝，回合继续
    return;
}

// 提问未声明（crates/app-server/src/sink.rs:181）
if !capabilities.user_questions {
    self.cancel(session_id, event);            // 取消整个回合
    return;
}
```

审批不声明 = 那一个操作失败；**提问不声明 = 整个回合死掉**。

所以「有回答者」与「没有回答者」必须用不同的声明，不能一刀切。

### 7.2 三条定案

**1. `user_questions` 的默认值保持 `false`，但 TUI 的实例声明 `true`。**

默认 `false` 的理由是「默认没有回答者」——此时声明 `true` 会让对端每次
想问问题就把整个回合取消掉（7.1 的第二条路径），比不问更糟。

但 **TUI 接上提问 UI 之后，它自己的实例必须声明 `true`**——
那正是本任务要达成状态：人看得见，就能答。这不是「不支持提问」，
是「没有人在看时不要声称能答」。

**2. `approval_requests` 不再由配置固定，跟着决策器走。**

现在 `initialize` 报的是静态配置（`crates/plugin-remote/src/connection.rs:256`）：

```rust
capabilities: ClientCapabilities {
    approval_requests: config.approval_requests,
    user_questions: config.user_questions,
},
```

`true` + `RejectAll` 的组合等于「告诉对端可以问我，然后每次都说不」——
既多一次往返，又不诚实。

改造后：`remote_plugin(decider, answerer)` 收到什么决策器就声明什么能力。

| 决策器 | 声明 | 服务端行为 |
| --- | --- | --- |
| `RejectAll`（内建、`exec`、工具） | `false` | 本地拒绝，回合继续，少一次往返 |
| TUI 的（浮层） | `true` | 请求发过来，人按键 |
| 宿主自己的 | 跟随宿主的实现 | |

**这比「加一个配置项」更小**：那个配置项本身就该消失，
因为它有机会与实际情况不符（`true` 却没有真决策器）。

**3. 审批浮层要标明「这是对端的」——但不给公共类型加字段。**

浮层的 `ApprovalRequest`（`crates/approval/src/model.rs:428`）与远端的
（`crates/plugin-remote/src/event.rs:81`）是**两个不同的类型**，
接线上本来就要做一次转换（远端的 `action` 是未解析的 `serde_json::Value`）。

所以标注放在转换点，用已有的 `backend.label()`（`"remote <url>"`）
拼进浮层的标题/说明：

```rust
format!("This is the peer's approval ({})", self.backend.label())
```

**不要**为这一个场景给公共的 `ApprovalRequest` 加字段——它服务本机与远端
两种审批，改公共类型不划算。而且既然真要弹给人看，
人必须知道那是**另一台机器**上的命令。

## 八、交付顺序

1. `feat(remote)`: `ApprovalDecider` 改异步 + 读循环 spawn + 测试（不改行为，先立不变量）
2. `feat(tui)`: 远端审批接进浮层 + 实测
3. `feat(cli)`: `remote` 子命令的 stderr 通道 + 非交互策略
4. `feat(remote)`: 提问接同一条通道
5. 文档：`site/content/docs/app-server.{mdx,en.mdx}` 与
   `plugin-rules`/`architecture` 里涉及远端审批的段落同步更新

每一步的验证命令按 `AGENTS.md` 的 Validation 一节执行全量：
`cargo fmt --all --check`、clippy `-D warnings`、`cargo xtask check`、
`cargo test --workspace --all-features`（先 `ulimit -n 65535`）。

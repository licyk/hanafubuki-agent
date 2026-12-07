# 被控端（app-server）：单一协议与双向对称（实施计划）

基线 `deae6c5c`（`v0.17.0`）。本计划处理三件事：

1. **补齐** `remote` 行（本仓库作为**客户端**）遗留的四处缺口；
2. **新建**被控端（本仓库作为**服务端**），**只说一套协议**——本仓库自己的；
3. **跨主机**：一台本仓库控另一台上的本仓库，主控与被控用**同一套协议**。

两件事方向相反，不要混：`remote` 是"我去控别人"，app-server 是"别人来控我"。

## 背景：现在有什么、缺什么

### 已有的积木（全部可直接复用）

| 积木 | 位置 |
| --- | --- |
| 提交回合（不阻塞，返回回执） | `AgentApplicationService::submit_turn_with_sink`（`crates/agent/src/service/turns.rs:57`） |
| 同步回合 | `start_turn`（`:34`） |
| 打断 / 引导 | `cancel_turn`（`:320`）、`steer_turn_with_sink`（`:262`） |
| 审批应答 | `resolve_approval`（`:379`） |
| 提问应答 | `resolve_user_input`（`:18`） |
| 建会话 | `create_session(mode, role)`（`crates/agent/src/service/sessions.rs:49`） |
| 事件流 | `AgentEventSink::emit`（`crates/kernel/src/model/event.rs:290`） |
| 事件回放 | `crates/agent/src/service/history.rs:20`（`AgentEventBatch`，含 `oldest_available_sequence`、`truncated`） |
| 会话生命周期 | `fork_session_before_turn` / `fork_session_at_head` / `archive_session` / `restore_session` / `delete_session_confirmed`（`sessions.rs`） |
| 设置写入 | `write_settings`、`set_plugin_options`、`write_setting_values` |
| 事件 JSON 契约 | `site/content/docs/json-events.en.mdx` |

**审批的接缝已经存在**，这是最关键的一点，之前容易被误判成"要从零写"：

- `ApprovalService::request_manual(action, context, timeout, offers_allow_for_session)`
  （`crates/approval/src/service.rs:190`）把请求挂起并返回 `ManualApprovalAdmission`
  （含 `request` 与 `waiter`）；
- 外部用 `resolve_approval(session_id, turn_id, generation, request_id, decision)` 应答；
- 超时 / abort 已有 `timeout()` / `abort()`；
- `crates/cli/src/exec/mod.rs:210` 已有一份完整的"收到 `approval_requested` → 问人 →
  `resolve_approval`"循环，服务端照抄这个结构即可。

所以 app-server 不需要新造审批机制，只需要**换一个应答来源**：从"终端里的人"换成
"连接的客户端"。

### 真正缺的三层

1. **协议层**：没有 RPC 方法表，没有参数/结果类型。
2. **传输层**：没有 `app-server` 子命令，没有 stdio/WS 载体。
3. **应答来源**：审批和提问目前只能由本地进程（TUI/`exec`）答，没有"转发给连接
   对端并等待"的路径。

## 设计决定（已定）

**D1. 只有一套协议：本仓库自己的。** 主控与被控用同一套，两个本仓库直接互控。
不为 Codex 协议做映射层。理由是实测出的能力缺口见下表，而协议本身是 JSON-RPC 2.0
加上方法名与载荷——**统一的关键不在帧，在语义**。

| 能力 | dsh SDK 协议（8 个方法） | Codex app-server（290 个方法） | 本仓库需要 |
| --- | --- | --- | --- |
| 建会话 | 隐式（首次见到 `sessionId` 才建） | `thread/start` | 显式，要能指定 role/mode |
| 下提示 | `session/prompt` | `turn/start` | 有 |
| **打断回合** | **没有** | `turn/interrupt` | **必需** |
| **工具级事件** | 无（`session.event` 不透明） | `item/started` / `item/completed` | **必需**（TUI/客户端要显示工具调用） |
| 会话列表 / fork / archive | 无 | 有 | 必需 |
| goal / review / subagent / worktree | 无 | 部分 | 必需（本仓库独有） |

dsh 的 8 个方法（`packages/sdk/protocol/src/types.ts:216-224`）**连中断都没有**，
Codex 的 290 个里大半是本仓库没有的面（account、attestation、codeMode）。两边都不
够用，硬套任一都会长期别扭。

**D2. 帧与事件体沿用本仓库既有的形状。** NDJSON JSON-RPC 2.0；事件体就是
`AgentEvent` 的 envelope 与 `kind.type`，即 `exec --json` 已经对外承诺的那份
（`site/content/docs/json-events.en.mdx`）。**不另建一套事件契约**，这是统一的最大
收益：`exec --json`、服务端通知、两个本仓库互控，说的是同一件事。

**D3. 协议由两边共用一份 crate。** `client` 与 `server` 都依赖
`hanafubuki-agent-app-server-protocol`，方法名和载荷只有一处定义。这样"自己既能当
主控又能当被控"不是靠文档约定，是**编译期保证**——改一处两边同时改。

**D4. 三种载体，一套帧。** stdio、WebSocket、（可选）relay 只换载体，帧不变。
`dsh-ws-transport` 的 `LineFramer` 已处理粘包、半包、UTF-8 跨块，可直接对照移植。

**D5. 默认不暴露给模型。** app-server 是宿主 API 的传输封装，不注册工具、不贡献
上下文段。

**D6. 新增两个 crate；**app-server 不是**插件行。

| crate | 层（`xtask/src/dependencies.rs` 的 `LAYERS`） | 职责 |
| --- | --- | --- |
| `hanafubuki-agent-app-server-protocol` | `&[]` | 方法名、参数/结果类型、错误码、帧编解码。只依赖 `serde` |
| `hanafubuki-agent-app-server` | `&[FACADE, 上面的协议 crate]` | 载体、会话登记表、审批桥；由 CLI 的子命令装配 |

**为什么不做成插件行**（与 `remote` 的关键区别）：

- 分层守门规定 plugin crate **必须**依赖 `contracts`，且**不得**依赖 `kernel` 或
  facade（`xtask/src/dependencies.rs:348-366`）。而被控端要驱动本仓库，必须调用
  facade 的 `submit_turn_with_sink`、`resolve_approval`、`resolve_user_input`、
  `create_session` —— 一个插件行拿不到这些。
- D5 已定"不暴露给模型"，插件行的作用（注册工具/上下文、供 `ctx.xxx` 取用）在这里
  没有对应物。

所以它是一个**普通 crate + CLI 子命令**，与 `hanafubuki-agent-update` 同一形态
（`xtask/src/dependencies.rs:186`：`("hanafubuki-agent-update", &[FOUNDATION])`）。
`tokio` 与 `tokio-tungstenite` 已在依赖树里，不新增第三方依赖。

**D7. 审批等待不阻塞读循环。** `remote` 插件已经踩过这个坑并写明：等一个人回答
期间必须继续读连接，否则撤回消息进不来（`site/content/docs/remote-control-protocol.en.mdx:70`）。
服务端同理，且方向相反。

**D8. `remote` 插件改成说这套协议，不再说 dsh 的。** 已实现的连接、分帧、隧道、
重连、审批 fail-closed 全部保留，只换 `protocol.rs` 的方法名与载荷，以及
`service.rs` 的少量适配。代价集中在 `crates/plugin-remote/src/protocol.rs`（279 行）
与 `connection.rs` 的载荷构造（475 行），约 750 行；换来的是**一套协议、双向对称、
编译期一致**。

---

# 第一部分：补齐 `remote` 的四处缺口

## 1.1 facade 没有公开的 `remoteAgent` 访问器（阻塞级）

**现状**：`crates/agent/src/host/manifest.rs:156-160` 挂载了 `remote` 行，但：

- `crates/agent/src/lib.rs` 没有任何 `plugin_remote` 的导出；
- 唯一的通用解析入口 `AgentHost::service::<T>(name)` 是 `pub(crate)`
  （`crates/agent/src/host/mod.rs:266-271`）；
- `grep -rn "RemoteAgentService" crates/agent/src` 命中数为 **0**。

配置生效、连接建立、然后闲置——功能对外等于不存在。

**改法**：在 facade 加一个与 `advisor_stats` 同构的 feature 调用，走
`AgentApplicationService::feature`（`crates/agent/src/service/features.rs:196`），
这样未运行的行会变成 `FeatureUnavailable { feature, reason }`，且 panic 受
`PluginFaults::guard_async` 保护：

```rust
// crates/agent/src/service/features.rs
impl AgentApplicationService {
    /// 每会话探询：不能长持 Arc，行重试后是新实例
    pub async fn remote_agent(&self) -> Result<..., AgentError> {
        self.feature("remote", |svc: Arc<RemoteAgentService>| async move {
            Ok(svc)
        })
        .await
    }
}
```

并在 `crates/agent/src/lib.rs` 导出 `RemoteAgentService` 与相关类型（`RemoteEvent`、
`PromptReceipt`、`QueryOutcome`、`RemoteConnection`、`ServerInfo`、`TunnelState`）。

**注意**：`feature` 返回的是本次调用的 `Arc`，调用方**不得**缓存（行重试会换实例）。

**测试**：`crates/agent/tests/` 里加一个公开 API 测试——行关闭时 `FeatureUnavailable`
且 `reason` 说明原因；行运行时能拿到服务。

## 1.2 宿主无法替换 `remote` 行（审批永远 fail-closed）

**现状**：`remote_plugin_rejecting()` 拒绝一切审批，自定义 `ApprovalDecider` 的路
被描述符查重挡住——`AgentPluginDescriptors::new` 遇到重名直接拒绝构建：

```text
the Agent plugin `remote` has two descriptors
```

（`crates/agent/src/host/descriptors.rs:520-527`）

**改法**：`crates/agent/src/host/descriptors.rs` 的 `AgentPluginDescriptors::new`
改为"宿主的同名行替换内置行"：先插内置，再插宿主，重名时**宿主胜**并记一条 info
日志。同理 `agent_plugin_manifest` 的 rows 需要让宿主的同名行替换内置的 `remote` 行。

**约束**：只对 `remote` 开放替换（白名单），不是所有行——否则一个宿主行就能替换
`execution`，扩大攻击面。实现上用一个常量 `REPLACEABLE_ROWS: &[&str] = &["remote"]`。

**测试**：宿主提供一个同名行 + 描述符时构建成功且用的是宿主那份；非白名单重名仍然
报错。

## 1.3 `dsh-ws-transport` 没有可执行入口

**现状**：`~/code_workspace/dsh-ws-transport/package.json` 没有 `bin`，只有库导出。
对端要起服务必须自己写脚本调 `connectionStreams(socket)` 喂给 dsh 的
`sdk-jsonrpc-server`。

**改法**：在该包加 `src/bin/serve.ts`：

```text
npx dsh-ws-serve --port 8765 --token-env DSH_WS_TOKEN [--require-initialize-token]
```

加上 `package.json` 的 `bin` 字段。这一项不属本仓库，改动要单独提交到那个仓库。

## 1.4 `config-reference` 未列 `[pluginOptions.remote]`

**现状**：`site/content/docs/config-reference{,.en}.mdx` 的 pluginOptions 表里
一项 `remote` 都没有，而 `cargo xtask check-config-reference` 仍然通过（既有覆盖
边界）。

**改法**：把 `crates/plugin-remote/src/config.rs:13-36` 的
`REMOTE_CONFIG_KEYS` 22 个键按现有表格风格逐行补进两份 mdx。这一项零风险，可先做。

---

# 第二部分：协议（一套，两边共用）

## 2.1 定义在哪

`crates/app-server-protocol`，只依赖 `serde`。`client` 与 `server` 都依赖它，
方法名与载荷一处定义。

## 2.2 方法（客户端 → 服务端）

| 方法 | 参数 | 结果 | 映射到 |
| --- | --- | --- | --- |
| `initialize` | `{ cwd, provider, model, clientInfo, capabilities? }` | `{ serverInfo: { name, version } }` | 握手 |
| `session/create` | `{ mode?, role? }` | `{ sessionId, mode, role }` | `create_session` |
| `session/resume` | `{ sessionId }` | `{}` | 恢复，不 replay 历史 |
| `session/prompt` | `{ sessionId, contentBlocks, timeZone? }` | `{ turnId, generation }` | `submit_turn_with_sink` |
| `session/steer` | `{ sessionId, text }` | `{ accepted }` | `steer_turn_with_sink` |
| `session/cancel` | `{ sessionId }` | `{}` | `cancel_turn` |
| `session/wait` | `{ sessionId }` | `{}` | 等该会话与其子代理 |
| `session/events` | `{ sessionId, fromSequence? }` | `AgentEventBatch` | 历史回放 |
| `session/list` | `{ ... }` | 会话摘要数组 | 列表 |
| `session/fork` | `{ sessionId, beforeTurnId?, atHead? }` | `{ sessionId }` | fork |
| `session/archive` / `session/restore` | `{ sessionId }` | `{}` | 归档 / 恢复 |
| `session/delete` | `{ sessionId, confirmed: true }` | `{}` | 删除 |
| `session/working-directory/get` / `set` | `{ sessionId, path? }` | `{ cwd }` | 工作目录 |
| `approval/answer` | `{ sessionId, turnId, generation, requestId, decision }` | `{}` | `resolve_approval` |
| `question/answer` | `{ sessionId, turnId, generation, requestId, answers }` | `{}` | `resolve_user_input` |
| `shutdown` | 无 | `{}` | 停机 |

## 2.3 通知（服务端 → 客户端）

| 方法 | 载荷 |
| --- | --- |
| `session.event` | `{ sessionId, event }` —— **所有**会话的事件，客户端按 `sessionId` 过滤 |
| `session.status` | `{ sessionId, status: "idle"\|"running" }` |
| `server.shutdown` | `{ reason }` |

`event` 就是 `AgentEvent` 原样：envelope（`sessionId`/`turnId`/`generation`/`sequence`/
`activity`）加 `kind`（`kind.type` 判别）。与 `exec --json` 逐字相同。

## 2.4 请求（服务端 → 客户端）

审批与提问要客户端作答，所以是请求不是通知：

| 方法 | 参数 | 结果 |
| --- | --- | --- |
| `approval/request` | `{ sessionId, turnId, generation, requestId, action, offersAllowForSession, expiresAtMs }` | `{ decision }` |
| `question/ask` | `{ sessionId, turnId, generation, requestId, questions }` | `{ answers }` 或 `{ cancelled: true }` |

`decision` 是 `allow_once` / `allow_for_session` / `deny`。`aborted`、`timed_out` 只由
服务端产生，客户端不该发。词汇与 `ApprovalUserDecision` 一致
（`crates/agent/src/lib.rs:267`），不需要中间映射。

`initialize.capabilities` 里客户端声明 `approvalRequests` / `userQuestions`；不说支持
就一律 fail-closed。

## 2.5 错误

未知方法 `-32601`；参数不合法 `-32602`（指出字段名）；handler 出错 `-32603`。
版本不兼容用一个自定义码，并在 `data` 里给双方版本——客户端据此提示升级，而不是
猜。

---

# 第三部分：对称实现

## 3.1 一个 crate，两个角色

```text
crates/app-server-protocol/   方法名、载荷、错误码、帧编解码（serde only）
crates/app-server/            Server：载体 + 会话登记 + 审批桥
crates/plugin-remote/         Client：改成说这套协议（保留连接/隧道/重连）
```

`Server` 与 `Client` 都依赖同一个 `app-server-protocol`。**改一处两边同时改**，这是
统一方案的编译期保证。

## 3.2 服务端要点

- `AppServerService` 持有：会话 → `(turnId, generation)` 登记表；待决审批/提问表；
  一个 `AgentEventSink`，`emit` 时把事件包成 `session.event` 写出。
- `session/prompt` 回**回执**（`turnId` + `generation`），不是结果。调用方等
  `turn_completed` 事件或 `session/wait`。
- `generation` 必须带：`resolve_approval` 要
  `(session_id, turn_id, generation)` 三元组，缺一个就是 `StaleApproval`。
- 审批 fail-closed：客户端断开、超时、答错 → 拒绝。迟到答复丢弃（撤回先把请求
  关掉）。
- 历史不重发：`session/resume` 只恢复；要历史用 `session/events` 带
  `fromSequence`。

## 3.3 客户端要点（改造 `plugin-remote`）

保留不动：`tunnel.rs`（472 行，`ssh -N -L` + TCP 探测）、`framing/`（分帧）、
`config.rs`（22 个键）、重连 worker、`ApprovalDecider` / `QuestionAnswerer` 的
fail-closed 结构。

要改：`protocol.rs`（279 行）换方法名与载荷；`connection.rs` 475 行里的载荷构造
跟着改；`service.rs` 316 行里 `query` 的斜杠命令路由需要重新定义——**新协议里
`session/prompt` 直接支持斜杠命令**，不再需要 dsh 那种 `prompt`/`query` 两条路。

这一改还顺手消掉一个旧问题：dsh 的 `session/query` 返回两种形态
（`kind: 'prompt'` / `kind: 'command'`），客户端得猜；新协议一种形态。

## 3.4 自控（A 主机控 B 主机，两侧都是本仓库）

```text
B 主机：hanafubuki-agent app-server --transport websocket --port 8765 --token-env T
A 主机：config.toml 的 [pluginOptions.remote]
          mode = "tunnel"
          url = "ws://127.0.0.1:8765"
          tunnelHost = "b-host"
          token = "…"
```

`tunnel` 模式**已经实现**，不需要新工作。三种可达路径：

| 场景 | `mode` | 说明 |
| --- | --- | --- |
| 同机 | `direct` | 直连 loopback |
| 有 SSH | `tunnel` | A 自起 `ssh -N -L`，拨本地回环端口 |
| 双方都能到跳板 | `relay` | 只转发帧，不懂方法名 |

**主控与被控说的是同一套协议**，所以两个本仓库能直接互控——这是这次方案的核心。

## 3.5 同一进程同时兼任（必须支持）

上面的部署把 A 和 B 分开讲，但真正要的是：**一个进程既是主控又是被控**。这不需要
额外机制，两条链路本来就是独立的：

| 角色 | 由谁提供 | 生命周期 |
| --- | --- | --- |
| 被控（服务端） | `app-server` 子命令监听 | 随进程启动，直到 `shutdown` 或 stdin EOF |
| 主控（客户端） | `remote` 插件行 | 随插件行挂载与重载 |

两者在同一个进程里共存没有冲突：一个是监听循环，一个是连接 worker，各自持有自己的
连接。**前提是 `remote` 行说新协议**（D8），否则进程自己和自己说的不是一套话。

需要确认实现上的两点：

1. **数据目录锁不冲突。** `DataDirLock::acquire` 用的是 `try_lock_shared`
   （`crates/agent/src/data_dir_lock.rs:36`），**共享锁**，所以同一数据目录可以有多个
   进程/角色持有。计划里不要在 `app-server` 子命令里额外加独占锁，否则同机会起不来。
2. **`remote` 的连接是 worker 里主动建立的。** `service.rs:87` 的 `connect` 由
   `plugin.rs` 的 scoped worker 循环调用，不依赖谁触发。所以只要 `[pluginOptions.remote]`
   配了 `url`，进程起来就会去连——**不需要先有入站连接**。

## 3.6 双向互控（A ↔ B）

两台都部署、都监听、都配了对方的 `remote`，就得到双向控制：

```text
A 主机：app-server --port 8765        +  remote.url = B 的地址
B 主机：app-server --port 8765        +  remote.url = A 的地址
```

每条连接是独立的会话集合，互不干扰。因此：

- A 控 B 的会话，与 B 控 A 的会话，是两组不同的 `sessionId`；
- 两侧的 `session.event` 只推各自连接上的会话，不会串台；
- 环回风险：若 A 的 `remote.url` 错配成自己的监听地址，会自己连自己。协议上说得通
  （同一套协议），但**没有实际意义**，且会建出一个空会话。这就是"不验证、不加限制"
  的边界——不拦，但 `doctor` 可以提示一次。

## 3.7 部署形态的三种组合

| 形态 | A | B | 用途 |
| --- | --- | --- | --- |
| 单向主控 | `remote` 客户端 | `app-server` 服务端 | 最常见：一台开发机控一台执行机 |
| 双向互控 | 两者都有 | 两者都有 | 两台互为主备，互相派活 |
| 同机自测 | 两者都有 | — | 一个进程兼两角色，用于验证协议 |

**第三种是开发期的关键**：不需要第二台机器就能验证对称性，因为 `direct` 模式直接
连自己的回环端口。

---

# 第四部分：载体

## 4.1 stdio

CLI 加子命令 `app-server`，`stdin` 读帧、`stdout` 写帧，**诊断一律走 `stderr`**
（stdout 只有帧，与 `exec --json` 同一约束）。

## 4.2 WebSocket

- 默认 `127.0.0.1:8765`；一条连接 = 一条 NDJSON 流，**不要**假设一条 WS message 是
  一帧。
- 心跳：定期 ping，超时未 pong 断开；背压：`bufferedAmount` 超阈值断开。
- 单帧上限 8 MiB（`dsh-ws-transport` 的 `MAX_FRAME_BYTES`）。
- **鉴权**：token 走 `?token=` 或首帧；默认拒绝无 token 连接；`--allow-anonymous`
  才放开；有连接数上限（默认 16）。
- 默认只绑 loopback。要公网可达，走 SSH 隧道或 relay，不要直接 `0.0.0.0`。

## 4.3 载体与协议分开

`transport/` 只负责"一行一帧"，不知道帧里说的是什么。协议 crate 只负责方法名与
载荷，不知道帧从哪来。两边靠一个泛型连接串起来——**换载体不动协议，改协议不动载体**。

stdio 与 WebSocket 共用同一套：`LineFramer`（粘包/半包/UTF-8 跨块）+ 请求 id 关联
（`HashMap<RequestId, oneshot>`）+ 通知分发。这部分 `plugin-remote` 已经实现过
（`crates/plugin-remote/src/connection.rs`、`framing/`），移植过来即可。

## 4.4 relay（可选）

`~/code_workspace/dsh-ws-relay` 已实现并测过：只按行搬帧、不懂方法名、双 token
（客户端只见 relay token，后端 token 永不外泄）、默认拒绝匿名、连接数上限 16。

它**不关心协议内容**，所以对统一后的协议照样可用——这也是选 relay 而不是做协议网关
的原因。

---

# 提交顺序

每步一个提交，各自可独立验证。**协议先立，客户端跟着改，最后才是跨机**——客户端改
完就验证了协议，不用等跨机。

1. `docs: add the app-server plan`（本文件）
2. `feat(config): list the remote row's options in the configuration reference` —— 1.4，零风险
3. `feat(agent): export the remote agent service` —— 1.1
4. `feat(agent): let a host replace the remote row` —— 1.2
5. `feat(app-server): define the protocol` —— 第二部分，crate 骨架 + 帧编解码
6. `feat(app-server): serve over stdio` —— 第四部分 4.1，服务端最小可用
7. `refactor(remote): speak the agent's own protocol` —— D8，客户端改说同一套
8. `test(remote): drive an app-server through its own protocol` —— 3.5 同机兼任（判据 1）
9. `feat(app-server): serve over websocket` —— 第四部分 4.2
10. `test(app-server): control one agent from another over a tunnel` —— 3.4 跨机（判据 2）
11. `test(app-server): control each other in both directions` —— 3.6 双向互控（判据 3）
12. `docs: document the app-server` —— 双语文档与站点锚点

`dsh-ws-transport` 的 `bin`（1.3）单独提交到那个仓库，与本仓库解耦。

第 7 步是这次方案的关键改动，也是唯一有回归风险的一步：`remote` 原有的
连接/隧道/重连/审批测试必须**先红后绿**地跟上新协议（`crates/plugin-remote/tests/`
现有 `connection.rs`、`questions.rs`、`tunnel.rs` 三套）。

第 8 步（同机兼任）**必须在第 9 步之前通过**：它不需要网络载体，用 stdio 或回环
就能验证协议对称性，是后面跨机步骤的基础。若第 8 步不过，跨机一定不过。

## 验收标准

统一协议有四个判据，覆盖协议、兼任、跨机与反向：

| # | 判据 | 验证什么 |
| --- | --- | --- |
| 1 | 同机一个进程兼两角色：`app-server` 监听 + `remote` 的 `direct` 连自己的回环端口，跑完一个真回合 | 协议自洽、数据目录锁不冲突、worker 主动连接 |
| 2 | 两机单向：A 用 `mode = "tunnel"` 控 B，跑完一个真回合 | 跨机路径 |
| 3 | 两机双向：A、B 都部署，各自配对方的 `remote`，A 控 B 与 B 控 A 同时成立 | 双向互控、会话不串台 |
| 4 | 审批往返：跨机场景下 B 的审批请求到达 A，A 批准后 B 继续 | `approval/request` 与 fail-closed |

第 1 条是开发期的主力判据——**不需要第二台机器**就能验证大部分语义。第 3 条才是
最终目标。

不需要"第三方客户端"判据，因为协议是自己的；第三方要接，照 `docs` 里的协议页实现
即可（与 `remote-control-protocol` 那份同样的定位）。

## 验证

按 AGENTS.md 的 Validation 节，全量跑：

```sh
ulimit -n 65536
cargo fmt --all --check
RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo xtask check
cargo test --workspace --all-features
```

`cargo xtask check` 的 10 项守门里与本计划相关的四项：

- **依赖表**：新 crate 必须在 `LAYERS` 里有行，plugin crate 必须依赖 `contracts`
  且不依赖 `kernel`/facade/其他 plugin。
- **源码布局**：有生产子模块就要 `foo/mod.rs`；`src/` 不得有 `#[path]`。
- **模块体积**：生产文件 ≤600 code lines，函数 ≤200。
- **notices**：新文件若在 `crates/tui/src` 下需登记 `[[original]]`；本计划不动 tui。

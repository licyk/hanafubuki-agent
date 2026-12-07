# TUI 解耦：让每个功能都只有一个来源

目标：终端界面对"谁在跑 Agent"这件事不再有第二套路径。今天本地会话与远端会话走两条路，凡是只在本地那条路上的调用点，就是远端缺的功能。做完之后，本地也是一个后端实现，与远端实现同构——就像 Codex。

## Codex 的做法（实测于 `../codex/codex-rs`）

| 事实 | 位置 |
| --- | --- |
| TUI 只有客户端一种身份 | `tui/Cargo.toml` 依赖 `codex-app-server-client`、`codex-app-server-daemon` |
| 本地也跑独立进程 | `app-server-daemon/src/launch.rs` 拉起 daemon，`app_server_control_socket_path` 给出 socket |
| 客户端有两种传输，一套协议 | `app-server-client/src/lib.rs:284` `enum AppServerClient { Cloud, InProcess, Remote }` |
| 进程内也是协议 | `InProcessAppServerClient` 发的是同一个 `ClientRequest`，收 `ServerNotification` |
| 请求句柄统一 | `enum AppServerRequestHandle { InProcess, Remote }` |

关键不是"本地也起进程"，而是**本地与远端共用同一组请求类型**。进程内只是一种传输（`InProcess`），不发 IPC 而已。

## 本仓库的现状

| 项 | 现状 |
| --- | --- |
| 入口 | `crates/cli/src/interactive.rs:84` `hanafubuki_agent_tui::run(events, &standalone.runtime, &agent, options)` |
| 桥 | `AgentBridge` 同时持有 `Arc<AgentRuntime>`、`AgentHandle` 与 `Arc<dyn AgentBackend>`（`agent_bridge/mod.rs:277`） |
| `Local` | 直接调 facade（`backend/local.rs`），**不经过协议** |
| `Remote` | 走 app-server 协议（`backend/remote.rs`） |
| 结果 | trait 上每加一个方法，就要写两份实现；只在 `Local` 上实现的，远端就没有 |

上一轮把 21 个方法迁到 trait 上，正是这个结构的必然结果：`clippy` 的 `never used` 逐条逼出"还有哪个调用点没迁"。

## 判据

一个调用点算迁完，当且仅当**它不再碰 `self.agent`**（`clone`/`runtime` 除外）。这条可机械检查，`grep -c "self\.agent\."` 逐文件下降即进度。

## 计划

### 阶段 1：抽出协议形态的请求层（不改行为）

把 `AgentBackend` 的 40 余个方法改成一次性、可枚举的请求：一个 `BackendCall` 枚举 + `dyn Fn(BackendCall) -> BackendFuture`。目的不是好看，是让"本地实现"与"远端实现"共用**同一份请求定义**，从而能对着 `app-server-protocol::method` 逐条核对覆盖。

判据：`backend/mod.rs` 的 trait 消失，`Local` 与 `Remote` 各实现一个 `call`。

### 阶段 2：把 `Local` 变成进程内协议客户端

`Local` 不再持有 `AgentHandle` 直接调 facade，而是把 `BackendCall` 编码成 `app-server-protocol` 的帧，交给一个进程内的 dispatch——就是 `crates/app-server` 已有的 `AppServer`，只是传输在进程内（对照 Codex 的 `InProcess`）。

收益：**本地与远端走同一段代码**。协议缺什么，本地立刻也缺，测试当场红。

风险：需要一条进程内 carrier（`transport/memory.rs` 已有 `memory` 传输，正是为此）。这一步不动 CLI 的进程模型。

### 阶段 3：剩下的 `self.agent` 调用点逐条归零

按现在的清点，还剩这些（`rg "self\.agent\.[a-z_]+\(" crates/tui/src/agent_bridge --glob '!*/tests/*'`）：

| 文件 | 调用 | 判定 |
| --- | --- | --- |
| `commands.rs` | 若干 | 迁 `BackendCall` |
| `side.rs` | `events_since` | 侧边会话的补读，迁协议 |
| `subagents.rs` | `navigation_root` 等 | 子代理都在同一 Agent 内，读它自己的即可，但入口要经 backend |
| `children.rs` | `resolve_approval` / `resolve_user_input` | **必须迁**：现在绕过了 backend，远端子代理的审批答不到 |
| `tasks.rs` | `background_status` | 对端的后台工作归对端（`2396e659`），保留本地 |
| `status.rs` | `background_status` | 同上，保留 |
| `sidebar_files.rs` | `watch_workspace_document`、`preview_patch` | 读的是对端的文件，需要 `fs/watch`；对端不支持时明说 |
| `replay.rs` | `present_tool_call` / `tool_display` | 渲染决定，保留本地（已在文档写明） |
| `sessions.rs` | `archive_session` / `restore_session` | 已有协议方法，**改走 backend** |

`children.rs` 是最要紧的一项：它现在是审批/提问的一个旁路，远端的子代理请求答不回去。

### 阶段 4（可选，Codex 形态）：TUI 与 server 分成两个进程

只有当阶段 1–3 做完、`Local` 与 `Remote` 已同构之后才有意义。那时把 daemon 拉起来只是一层薄外壳：`cli` 起 `app-server`（unix socket 或 loopback），TUI 用 `Remote` 连它。

不做的理由：多一个进程就多一份生命周期、日志、崩溃恢复；而收益（崩溃隔离、多客户端共享一个 Agent）目前没有需求。**建议先不做**，等阶段 1–3 落地后按实际需要再评。

## 先做哪一项

按收益/成本排序：

1. `children.rs` 的审批与提问走 backend（真实缺陷，改动小）。
2. `sessions.rs` 的归档/恢复走 backend（协议已存在，纯遗漏）。
3. 阶段 1 的请求层（为 2 后面所有迁移铺路）。
4. `sidebar_files.rs` 的 `fs/watch`（需要新协议方法）。
5. 阶段 2 的进程内协议客户端（结构性，改动最大）。

第 1、2 项已完成（`276ae645`）。其余每一项的写法、Codex 的对应物、代价与判据见
[`tui-decoupling-design.md`](tui-decoupling-design.md)。

## 验证

- `cargo xtask check`、`cargo clippy -D warnings`、`cargo test -p hanafubuki-agent-tui`
- 每迁一块后：两进程实测该功能（`/remote` 连本机另一个 `app-server`）
- 阶段 2 之后：`grep -c "self\.agent\." crates/tui/src/agent_bridge/*.rs` 应只剩渲染与本地专属项

# 远端 TUI：把界面接到另一个 Agent（实施计划）

基线 `3b4bfbf0`。目标是让终端界面驱动**另一台机器上的 Agent**，开发体验与本地一致：会话、回合、审批提问、模型与档位、插件与 MCP、Skills、goal、hooks、review，以及设置与历史。

## 已完成（不要重做）

### 抽象层

- `AgentBridge` 持有 `Arc<dyn AgentBackend>`（`crates/tui/src/agent_bridge/backend/`）。
- `Local` = 直接调门面；`Remote` = 走 app-server 协议。
- trait 只声明**已经迁移过调用点**的方法 —— 这条规则让 `cargo clippy -D warnings` 的 `never used` 成为"还有调用点没迁"的自动检查。
- `spawn_with(|runtime| async { … })` 是不需要 `AgentHandle` 的派发点。

**注意**：`spawn` 的闭包**不得** `move` 走 `self` 的借用 —— `review` 的一次改动因此让回执送不到界面（编译通过、测试失败）。需要 backend 时用 `self.backend.clone()` 在闭包外取。

### 会话与回合

| 方法 | 说明 |
| --- | --- |
| `create_session` / `snapshot` / `submit_turn` / `steer_turn` / `cancel_turn` / `events_since` | 回合的核心 |
| `resolve_approval` / `resolve_user_input` | 审批与提问的应答（已改为异步，因为对端必须异步） |
| `set_session_model` / `set_session_mode` / `set_session_role` / `set_session_effort` | 会话的四个限定 |

### 管理面（只读）

`plugin_status`、`list_skills`、`mcp_snapshot`、`packages`、`marketplaces`、`hooks_list`、`review_targets`，以及 goal 的五个（`goal`/`set_goal`/`clear_goal`/`pause_goal`/`resume_goal`）。

### 类型可跨进程

凡作为**答复**传递的类型都双向可序列化（`Deserialize` 与 `Serialize` 并列）。规则与例外写在 `site/content/docs/app-server.en.mdx` 的「What a type must be to cross」一节，往返测试在 `crates/agent/tests/cross_process_types.rs`。

判据是 **JSON**，不是 `PartialEq`：某些字段其 `PartialEq` 判定不同，而跨进程的字节一致。

### 协议侧

`crates/app-server-protocol` 已声明：`initialize`、`session/{create,resume,prompt,steer,cancel,wait,events,snapshot,list,fork,archive,restore,delete,set-model,set-mode,set-role,set-effort,working-directory/*}`、`approval/answer`、`question/answer`、`plugins/status`、`skills/list`、`mcp/snapshot`、`packages/status`、`hooks/list`、`review/targets`、`goal/*`、`shutdown`，以及通知 `session.event`/`session.status`/`server.shutdown` 与服务端请求 `approval/request`/`question/ask`。

服务端按回答什么拆成三个文件：`dispatch/mod.rs`（循环、握手、回合）、`dispatch/sessions.rs`（生命周期）、`dispatch/manage.rs`（Agent 自身状态）。

### `/remote` 命令

`/remote URL` 连接对端并切换 backend；`/remote` 无参数说明当前驱动的是谁。对端会话 id 被重编号到十亿以上，与本地 id 空间不相交；事件的 `sessionId` 在进入循环前被改写。

凭据只来自 `[pluginOptions.remote]`，命令行只给端点。

## 剩余工作

以下 54 个门面调用仍只在本地路径上。每块的做法与已完成的一致：**协议方法 → 服务端 → 客户端 → trait → 两端实现 → 迁移调用点**，每块一个提交。

### 1. worktree

`worktree_create`、`worktree_bind`（`crates/tui/src/agent_bridge/commands.rs` 的 `/worktree`）。

协议：`worktree/create` `{ repository, name? }` → `{ path, branch }`；`worktree/bind` `{ sessionId, path }`。

注意：worktree 是**本机文件系统**概念。远端会话的 worktree 在对端机器上，所以这条路只在"驱动对端、在对端开 worktree"时成立；本地 worktree 与远端会话不应混用。**先确认这一点再实现**。

### 2. subagents

`background_status`、`resume_background_wakes`、`close_background_terminal`、`close_side_conversation`（`background.rs`、`children.rs`、`side.rs`、`subagents.rs`）。

协议：`background/status` `{ sessionId }` → 状态；`background/resume` `{ sessionId }`；`background/close-terminal` `{ sessionId, id }`。

### 3. settings

`settings_catalog`、`settings_view`、`run_settings_action`、`write_setting_values`、`tui_preferences`、`write_tui_preferences`、`config_layer_warnings`、`provider_registry_snapshot`、`roles`、`sandbox_status`、`session_permission_mode`、`session_sandbox_mode`、`setup_default_windows_sandbox`。

这是最大一块。`SettingsCatalog` 与 `AgentSettingsView` 已可跨进程；`settings/action` 与 `settings/write` 是写操作，改的是**对端**的配置 —— 实现时要明确提示这一点，避免用户以为改的是本机。

`tui_preferences` 与 `write_tui_preferences` **不应**远端化：界面偏好是本机的。

### 4. 历史与文档

`read_transcript_page`、`recent_user_messages`、`read_workspace_document`、`preview_patch`、`present_tool_call`、`tool_display`、`edit_from_turn`、`rename_session`、`suggest_session_title`、`archive_session`、`restore_session`、`delete_session_confirmed`、`list_sessions_page`、`advisor_stats`、`advisor_session_status`、`memory_status`、`memory_session_contribution`、`set_memory_session_contribution`、`reset_memory`、`grant_package_permissions`、`set_package_settings`、`start_review`、`submit_wake_turn_with_sink`、`workspace_roots`。

其中 `read_workspace_document`、`workspace_roots`、`preview_patch`、`present_tool_call` 是**本机文件系统**的读取：远端会话的文件在对端，需要单独的「对端文件」通道，不能简单套用。

### 5. 管理面的写操作（有意保留本地）

插件启停、包更新卸载、MCP 登录、hook 的启用与信任、review 的运行：这些改的是**执行它们的那个 Agent** 的状态，保留为本地调用是正确设计，不是遗漏。若将来要远端化，需要先决定"界面改的是本机还是对端"。

## 判据

每完成一块：

```sh
cargo fmt --all --check
RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo xtask check
cargo test -p hanafubuki-agent-tui --all-features
```

全部完成后跑 `cargo test --workspace --all-features`，再做两进程实机测试（见 `site/content/docs/app-server.en.mdx`）。

## 已知的坑

- **闭包不得借用 `self`**（见上）。
- 模块体积：`dispatch/mod.rs` 曾到 661 行；加方法前先看 `cargo xtask check-module-size`。
- `AgentError` 的 `FeatureUnavailable` 区分在迁移后会丢失（backend 返回 `String`）。已迁移处接受这一点；若某处依赖它来隐藏界面元素，需改用 `is_remote()` 或先查能力。
- 远端的 `sessionId` 与本机 id 空间不相交：任何把 id 当本地会话用的地方都要确认。

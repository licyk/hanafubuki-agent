# TUI 侧边栏、侧边对话、Subagent 与冷启动恢复：分析与任务文档

本文记录四项问题的代码分析、修复方案、测试矩阵和实施顺序。分析基于当前仓库 `main` 分支（提交 `6aed6d67`），目标是在不扩大无关策略边界的前提下完成修复。

## 1. 冷启动恢复出现 `■ agent session not found (-32603)`

### 现象

冷启动后恢复一个同时包含侧边对话和 subagent 的主会话时，TUI 可能显示：

```text
■ agent session not found (-32603)
```

### 相关代码路径

- 主会话恢复：`crates/tui/src/agent_bridge/startup.rs`、`crates/tui/src/agent_bridge/resume.rs`
- 远程恢复与发送：`crates/tui/src/agent_bridge/backend/resume.rs`、`crates/tui/src/agent_bridge/backend/remote/`
- TUI 恢复后的自动读取：`crates/tui/src/agent_bridge/status.rs`、`side_prompts.rs`、`subagents.rs`、`children.rs`
- 侧栏与侧边对话读取：`crates/tui/src/agent_bridge/side.rs`、`crates/tui/src/app/workspace/sidebar/prompts.rs`
- 服务端读取入口：`crates/agent/src/service/history.rs`、`crates/agent/src/service/children.rs`、`crates/agent/src/service/session_status.rs`、`crates/agent/src/wake/tasks.rs`、`crates/agent/src/plugins/subagents/service/statuses.rs`
- RPC 映射：`crates/app-server/src/dispatch/side.rs`、`crates/app-server/src/dispatch/sessions.rs`、`crates/app-server/src/dispatch/manage.rs`

### 根因分析

1. 启动恢复不是无差别加载全部磁盘会话。`crates/history/src/store/query/session.rs:38` 只查询 `lifecycle = 'available' AND recovery_needed = 1` 的会话；已经正常结束、无需恢复的持久会话仍留在磁盘，直到被显式打开或按需激活。
2. 主会话被恢复后，TUI 会开始为侧栏、状态、子代理和侧边对话读取数据，但被引用的侧边对话和 subagent 会话不一定已经进入当前进程的内存 `SessionTable`。
3. 多条读取路径直接使用内存快照或只读内存的查询，而不是“必要时从磁盘激活后再读取”的语义：
   - `crates/agent/src/service/children.rs:61` 的 `side_prompt` 调用 `self.snapshot(side)`；
   - `crates/agent/src/plugins/subagents/service/statuses.rs` 在读取子代理状态/最后回答时，可能读取尚未加载的子代理；
   - `crates/tui/src/agent_bridge/subagents.rs:247` 的 `navigation_root` 与 `navigation_agents` 直接读取 `read_snapshot`；
   - `crates/agent/src/wake/tasks.rs` 的树和终端读取也会经过会话快照路径。
4. 服务端把 `SessionNotFound`（`crates/session-types/src/model/error.rs` 中显示为 `agent session not found`）包装为 JSON-RPC 内部错误 `-32603`：
   - `crates/app-server/src/dispatch/side.rs:54` → `side_prompt`
   - `crates/app-server/src/dispatch/sessions.rs:59` → `session_snapshot`
   - `crates/app-server/src/dispatch/manage.rs:475` → `background_tasks`
   - 其他类似读取接口也使用 `RpcError::internal`。
5. TUI 在恢复主会话后自动触发状态、侧栏、提示词和子代理读取；这些调用与尚未激活的子会话叠加，就形成用户看到的 `-32603` 错误。

### 修复方案

1. **统一读取语义。**
   - 区分“只读当前进程内存快照”和“用户/界面查询时的可恢复读取”。
   - 对 `side_prompt`、子代理状态与最后回答、状态视图等界面查询入口，在读取前按需调用已有的 `activate_session`/`activate_recovered_session` 路径，从磁盘激活会话。
   - 不改变内部运行中控制路径对“会话必须已加载”的前提；避免为了展示查询而产生错误的生命周期副作用。
2. **修复核心读取链。**
   - 检查并调整 `crates/agent/src/service/children.rs`、`crates/agent/src/plugins/subagents/service/statuses.rs`、`crates/agent/src/wake/tasks.rs` 及 `crates/agent/src/plugins/subagents/service/runs.rs` 中由查询触发的未加载会话读取。
3. **修复 TUI 对子会话的读取。**
   - `crates/tui/src/agent_bridge/side.rs`、`side_prompts.rs`、`subagents.rs`、`status.rs` 不能假设主会话已加载就意味着其子会话也已加载。
   - 恢复后的自动读取应与服务端按需激活配合，继续利用内核已有的 `load_once` 合并并发激活，不引入额外缓存层。
4. **保留并区分错误语义。**
   - 真正不存在的会话继续返回 `SessionNotFound`；
   - 存在但恢复失败时沿用 `SESSION_RECOVERY_FAILED`（`crates/app-server-protocol/src/error.rs` 的 `-32012`）；
   - 用户查询不应把可恢复的未加载状态笼统显示为内部错误 `-32603`。

### 测试计划

- `crates/agent/src/tests/recovery.rs` 或新增恢复测试：
  - 重启后仅恢复主会话，不手动打开侧边对话和 subagent；
  - 调用 `side_prompt`、子代理列表/状态、最后回答和状态视图，均应成功；
  - 不存在的会话仍返回正确的 `SessionNotFound`；
  - 父会话恢复不会改写子会话的模型、权限和历史。
- `crates/tui/src/app/tests/side.rs` / `sidebar.rs`：
  - 冷启动恢复包含侧边对话和 subagent 的主会话；
  - 打开侧栏和子代理列表时不应出现 `■ agent session not found (-32603)`；
  - 恢复后侧边对话和 subagent 可继续读取/打开。
- `crates/app-server/tests`：
  - 重启服务端后恢复主会话，直接调用 `side/list`、`side/prompt`、`background/tasks`、`session/snapshot`，验证 RPC 层行为。

## 2. 去掉侧边栏文件访问的工作区限制

### 相关代码路径

- `crates/workspace-fs/src/policy.rs:146`：`resolve_browser_path`
- `crates/agent/src/workspace_browser.rs:31-42,154-232`：`browser_policy`、`browse_workspace_directory`、`resolve_document_link`、`read_workspace_document`、`watch_workspace_document`
- `crates/tui/src/agent_bridge/sidebar_files.rs`
- `crates/tui/src/agent_bridge/backend/documents.rs`
- `crates/app-server/src/dispatch/manage.rs`：`fs/read`、`fs/list`、`fs/watch`、`fs/document-link`
- `crates/agent/src/tests/session_workspaces.rs:282` 现有浏览器测试

### 根因分析

当前限制不是只有 TUI 层，而是由 agent 的人工浏览层继承了 `WorkspaceFsPolicy`：

1. `crates/workspace-fs/src/policy.rs:146` 的 `resolve_browser_path` 仍要求路径位于 `workspace_roots` 内，否则返回 `file is outside the conversation workspace`。
2. `crates/agent/src/workspace_browser.rs:31` 的 `browser_policy` 用 `WorkspaceFsPolicy::new(roots, protected_roots)` 构造策略，导致所有浏览器入口都继承工作区根限制。
3. `protected_roots`（应用数据、日志等）是独立的应用受保护目录策略；它与“工作区之外不可访问”不是同一条限制。

### 修复方案

1. **只放开人工浏览层，不改模型文件工具策略。**
   - 不直接放宽供 `read_file`、`apply_patch` 和插件复用的 `WorkspaceFsPolicy` 工作区边界。
   - 在 `crates/agent/src/workspace_browser.rs` 建立人工浏览专用的路径解析路径：允许工作区外的已存在绝对路径（以及合理展开的 `~`），但继续执行：
     - 路径规范化、符号链接解析和路径安全处理；
     - `protected_roots` 拒绝；
     - 普通文件预览大小限制（保持当前 1 MiB 预览语义）；
     - 读取、监听和目录列出所需的实际文件系统错误处理。
   - `browse_workspace_directory` 允许列出任意已存在目录的子项和父目录，不再因位于工作区外拒绝；过滤 protected roots 和不可读条目。
   - `read_workspace_document`、`watch_workspace_document`、`resolve_document_link` 使用同一人工浏览策略。相对路径仍按当前会话首个工作区根解析，绝对路径不再受工作区根限制。
2. **保持本地和远程一致。**
   - `crates/app-server/src/dispatch/manage.rs` 的 `fs/read`、`fs/list`、`fs/watch`、`fs/document-link` 统一调用 facade 方法，因此服务端修改后本地与远程侧边栏行为一致。
   - `/cd` 的 `list_directories` 继续只列目录并保留 protected roots 过滤，不与侧边栏文件浏览混为一谈。
3. **UI 行为。**
   - 保留工作区根作为快速入口，但不再阻止 `../` 或工作区外绝对路径。
   - 工作区外 Markdown 链接、文档链接和工作区外目录应可直接打开预览，除非命中 protected roots。
   - 检查 `crates/tui/src/app/workspace/sidebar/chooser/rows.rs` 中路径标签，确保工作区外路径的显示和相对路径回退正确。

### 测试计划

- 更新 `crates/agent/src/tests/session_workspaces.rs:282`：
  - `browse_workspace_directory(Some(id), outside.path())` 不再因工作区外失败；
  - 工作区外文件可以 `read_workspace_document`、`resolve_document_link`、`watch_workspace_document`；
  - `protected_roots` 内文件仍被拒绝；
  - 模型 `read_file`/`apply_patch` 对 workspace 的限制测试保持不变，证明只放开浏览层。
- 增加 TUI 端到端测试：
  - 在工作区外创建文件，通过侧边栏或文档链接打开并预览；
  - 断言显示文件内容且不出现 `outside the conversation workspace`。
- 增加远程 app-server 测试：
  - 远程连接的 `fs/list`、`fs/read`、`fs/watch`、`fs/document-link` 可以访问工作区外普通文件。

### 文档同步

- `site/content/docs/terminal-interface.en.mdx` 和 `site/content/docs/terminal-interface.mdx`：更新侧边栏与文档浏览的 workspace 边界说明。
- 如 `site/content/docs/internals.en.mdx` 或 `architecture` 页面提及浏览器工作区限制，同步更新。

## 3. 放宽 subagent `task_name` 的严格校验

### 相关代码路径

- `crates/agent/src/plugins/subagents/tools.rs:53,250-265`：`MAXIMUM_TASK_NAME_CHARS`、`spawn_arguments`
- `crates/agent/src/plugins/subagents/presenter.rs`
- `crates/agent/src/plugins/subagents/service/mod.rs`：创建、重命名、解析目标
- `crates/agent/src/plugins/subagents/tests/`

### 根因分析

`spawn_arguments` 先通过 `required_text` 读取 `task_name`，随后额外要求所有字符必须为 ASCII 小写字母、数字或下划线：

```rust
if !task_name.chars().all(|character| {
    character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
}) {
    return Err(ToolCallValidationError::InvalidArgumentAt {
        path: "task_name".to_string(),
        reason: "use lowercase letters, digits, and underscores".to_string(),
    }
    .into());
}
```

而底层 `AgentSessionTitle`（`crates/session-types/src/model/session.rs`）只要求标题非空、最多 80 字符且不含控制字符，并不要求 ASCII 小写字母/数字/下划线。因此这是工具参数层的额外限制，导致模型使用允许之外名称时被拒绝。

### 修复方案

1. **移除 ASCII 字符白名单。**
   - 在 `spawn_arguments` 删除上述字符限制。
   - 保留 `required_text` 的必要边界：非空、长度限制（当前 `MAXIMUM_TASK_NAME_CHARS = 64`）、不含 NUL 和换行。
   - 允许 Unicode 可打印字符、空格、连字符、点等标题可接受的文本；如果希望避免控制字符，统一在参数层拒绝控制字符，而不是恢复 ASCII 白名单。
2. **同步工具 schema 描述。**
   - 将 `spawn_agent` 的 `task_name` 描述从“小写字母、数字和下划线”改为非空单行文本和长度约束。
3. **保留现有业务约束。**
   - 同一父会话中任务名唯一；
   - `list_agents`、`send_message`、`followup_task`、`interrupt_agent` 继续按完整任务名或 session id 解析；
   - 拒绝不合法名称时不创建半成品 subagent。

### 测试计划

- 在 `crates/agent/src/plugins/subagents/tests` 增加或调整测试：
  - 大写字母、空格、连字符、点、中文、emoji 等 `task_name` 可以成功创建；
  - 空名、超长名、含控制字符/换行仍被拒绝；
  - 创建后 `list_agents` 返回原任务名；
  - 用该名称和 id 调用消息/跟进/中断工具可正确解析；
  - 重复名称仍被拒绝；
  - 被拒绝的调用不会留下 subagent。

### 文档同步

- 更新 `site/content/docs/tools.en.mdx` 与 `site/content/docs/tools.mdx` 中 `spawn_agent` 的 `task_name` 字符限制说明。

## 4. 侧边对话支持调整模型和思考强度

### 相关代码路径

- `crates/tui/src/commands/side.rs:15-36`：`SECOND_CONVERSATION_COMMANDS`、`side_commands`
- `crates/tui/src/chatwidget/second.rs:101-124`：`allow_side_commands` / 第二对话命令作用域
- `crates/tui/src/app/workspace/mod.rs`：`install_second` 设置 side 命令范围
- `crates/tui/src/bottom_pane/chat_composer/popups.rs:64-75`：`command_allowed` / `set_command_scope`
- `crates/tui/src/agent_bridge/effort.rs`：`/effort` 的列表、设置和步进
- `crates/tui/src/agent_bridge/commands.rs:171`：`/model` 设置模型
- `crates/tui/src/agent_bridge/backend/local.rs`、`backend/remote/mod.rs`：session model/effort 调用
- `crates/tui/src/commands/tests/snapshots/hanafubuki_agent_tui__commands__tests__command_owners.snap`

### 根因分析

后端已经按 session id 支持模型和思考强度修改：

- `AgentCommand::SetModel` 读取当前会话快照并调用 `Backend::set_session_model`；
- `EffortCall` 读取当前会话并通过 `set_session_effort` 修改；
- side conversation 使用独立 `AgentBridge` 和独立 `session_id`，`/model`、`/effort` 的 `current()` 会指向该 side session。

实际拦截发生在 TUI 命令作用域：

- `SECOND_CONVERSATION_COMMANDS` 不包含 `model` 和 `effort`；
- `side_commands(saved)` 只额外加入 `side`、`rename` 和保存对话的 `archive`；
- `ChatWidget::second` 和 `allow_side_commands` 用这个列表调用 `set_command_scope`，因此侧边对话中的 `/model`、`/effort` 被判定为不可用。

### 修复方案

1. **扩展侧边对话命令范围。**
   - 在 `SECOND_CONVERSATION_COMMANDS` 或 `side_commands` 中加入 `model`、`effort`。
   - 临时和已保存侧边对话都允许这两个命令；其余命令范围保持现状，不顺带放开整个主对话命令集。
2. **确认使用 side bridge 的 session。**
   - 每个 side tab 使用自己的 companion bridge、`session_id` 和 event sender；
   - `/model`、`/effort` 的命令回复与 `TurnUpdate` 应回到对应 side tab，不得修改主会话的状态、模型或思考强度；
   - 检查 `app/workspace/routing.rs` 的路由规则，补充 parked/hidden/second tab 的回归测试。
3. **确认持久化和运行中语义。**
   - 修改写入 side session 自身配置，保存的 side conversation 关闭/重开及冷启动恢复后保留其选择；
   - 运行中修改沿用内核现有语义：当前回合保持原选择，下一个采样步骤使用新选择，不被主会话模型策略覆盖。
4. **保持工具和 UI 状态同步。**
   - `/model` 列表的 current、`/effort` 的选项和提示基于 side session；
   - `ModelChanged`、`EffortChanged` 通过 side bridge 更新 side 状态栏和 transcript。

### 测试计划

- 更新 `crates/tui/src/commands/subagents/tests.rs` 中“第二个对话只运行自己的命令”：
  - `second` 现在可以运行 `/model`、`/effort`；
  - popup 中出现这两个命令。
- 更新命令所有权快照 `...__commands__tests__command_owners.snap`，让 `model`、`effort` 归属反映 `main + side`。
- 增加 `crates/tui/src/app/tests/side.rs` 端到端测试：
  - side conversation 中 `/model` 选择模型后，side session 模型改变，主会话不变；
  - side conversation 中 `/effort low` 或 picker 修改后，side session 思考强度改变，主会话不变；
  - 切回主会话后主会话 model/effort 未被污染；
  - 已保存 side conversation 修改后重开仍保留选择；
  - 侧边对话运行中修改按现有 turn 边界语义生效。

### 文档同步

- 更新 `site/content/docs/terminal-interface.en.mdx` 与 `site/content/docs/terminal-interface.mdx` 的侧边对话命令列表，加入 `/model`、`/effort` 并说明它们只修改该侧边对话。
- 如 `architecture` / `internals` 描述 second conversation 命令范围，同步更新。

## 实施顺序

1. **冷启动恢复读取修复**：优先处理，因为它直接阻断恢复后的会话使用。
2. **侧边栏文件访问放开**：集中修改人工浏览层并保持 workspace-fs 模型工具策略隔离。
3. **subagent `task_name` 校验放宽**：集中修改 `spawn_arguments` 与 schema，并补齐名称生命周期测试。
4. **侧边对话 `/model`、`/effort` 放开**：修改命令作用域、路由和对应测试/快照。

## 验证命令

每项变更完成后运行对应 crate 的定向测试；最终按仓库要求执行：

```bash
cargo fmt --all --check
RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo xtask check
cargo test --workspace --all-features
```

文档变更还需检查 `site/content/docs/*.mdx` 与 `*.en.mdx` 双语同步，并核对文档内引用的路径和标题锚点。

## 风险与边界

- 冷启动修复不能改变“内部运行路径要求已加载会话”的约束，也不能让展示查询意外恢复/启动不应恢复的后台工作。
- 侧边栏访问放开只针对人工浏览和文档预览，不应放宽模型文件工具、插件 workspace 权限或受保护应用目录。
- `task_name` 放开后仍需保留非空、长度、控制字符安全、同父会话唯一等必要约束。
- 侧边对话模型/思考强度修改必须严格绑定 side bridge 和 side session id，防止异步回复误改主会话。

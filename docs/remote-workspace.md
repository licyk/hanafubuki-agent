# 远端连接的工作区：现在是错的

交给主对话执行。这是**行为缺陷**，不只是文档问题。

## 零、已定的两个决定

设计问题已在交接前定案，**照做即可，不必再选**：

| 决定 | 内容 |
| --- | --- |
| 工作区语义 | **方案 B**：远端只做会话级（`session/working-directory/set`）；无会话时客户端记住并在会话创建后应用。**不补**进程级远端工作区方法。见 4.2.1 |
| `initialize.cwd` | **删除**（协议字段 + `RemoteConfig.cwd` + 各处 schema/文档），因为它没有实现的可能。见 4.4 |

代价是**本机与远端的 `/cd` 语义不同**（本机进程级、远端会话级），
这个差异是有意的，必须写进文档，不能假装一致。

## 一、实测到的现象

服务端在 `/tmp/cdtest` 起 daemon，客户端配置
`[pluginOptions.remote] cwd = "/tmp/cdtest/peerwork"`，
在 TUI 里 `/remote` 连上后：

```
标题栏:  directory: /root/code_workspace/hanafubuki-agent
状态栏:  deepseek-v4.1-flash · ~/code_workspace/hanafubuki-agent

让对端执行 pwd，返回:
  /root/code_workspace/hanafubuki-agent
```

即：**对端的工作区是客户端启动时的目录**，而 `cwd` 配置完全没生效。
人在 TUI 里看到的、和对端实际执行的位置，两者恰好相同，
而这只是因为都指向了本机路径，不是因为配置起了作用。

## 二、三层原因（都已定位到行）

### 2.1 `[pluginOptions.remote] cwd` 被服务端丢弃

协议里它是有承诺的。`crates/app-server-protocol/src/payload.rs:9`：

```rust
pub struct InitializeParams {
    /// The working directory the runtime opens in.
    pub cwd: String,
```

但服务端解出来就没再读过。`crates/app-server/src/dispatch/mod.rs:233`：

```rust
fn initialize(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
    let params: InitializeParams = decode(params)?;
    if params.protocol_version != PROTOCOL_VERSION { /* ... */ }
    *self.capabilities.lock() = params.capabilities;
    // params.cwd 再也没被使用
    to_value(InitializeResult { /* ... */ })
}
```

所以对端的工作区实际上是 **`app-server` 进程自己的启动目录**，
与客户端配置无关。

### 2.2 TUI 的 `/cd` 改的是本机 runtime

`crates/tui/src/agent_bridge/workspace.rs:34`：

```rust
pub(super) fn change_directory(&mut self, path: PathBuf) {
    let runtime = self.runtime.clone();          // 本机的 AgentRuntime
    self.blocking_session_call("cd", move |_| {
        runtime.set_working_directory(&path)     // 改本机
            .map(|roots| SessionReply::DirectoryChanged(roots.into_vec()))
    });
}
```

远端连接后 `/cd` 静默改本机目录，对端毫发无损。

### 2.3 backend trait 没有目录方法

`crates/tui/src/agent_bridge/backend/mod.rs` 里**没有**任何
working-directory 相关的方法，所以 TUI 就算想走远端也无路可走。

## 三、好消息：协议与两端都已经具备能力

不需要新协议。三件东西都在：

| 部分 | 位置 |
| --- | --- |
| 方法常量 | `crates/app-server-protocol/src/method.rs:37` `session/working-directory/set` |
| 服务端实现 | `crates/app-server/src/dispatch/sessions.rs:128`，转 `set_session_workspace` 并回报新 roots |
| 客户端方法 | `crates/plugin-remote/src/service/mod.rs:348` `set_working_directory(session_id, path)` |

**缺的只是 TUI 的接线。**

## 四、修法

### 4.1 给 backend 加两个方法

```rust
// backend/mod.rs
/// `session`'s workspace becomes `path`; the roots after the change.
fn set_working_directory(
    &self,
    session_id: AgentSessionId,
    path: std::path::PathBuf,
) -> BackendFuture<'_, Vec<std::path::PathBuf>>;

/// The roots `session` works in now.
fn workspace_roots(
    &self,
    session_id: Option<AgentSessionId>,
) -> BackendFuture<'_, Vec<std::path::PathBuf>>;
```

- `Local`：转 `self.agent.set_session_workspace` / 现有 `workspace_roots`。
- `Remote`：转 `self.service.set_working_directory(peer?, path)`，
  再把回报的 roots（对端路径）带回。

**`workspace_roots` 的情况要看清，别误以为它已经能用。**
`Remote::workspace_roots` 的确**已经写了**（`backend/remote/mod.rs:357`，
问对端要 roots），但它**不在 trait 里**，所以 `AgentBridge`
从来没走过它——真正被调用的是 `AgentBridge::workspace_roots`
（`crates/tui/src/agent_bridge/commands.rs:352`）：

```rust
pub(crate) fn workspace_roots(&self) -> Vec<PathBuf> {
    self.agent                    // ← 本机 facade，不是 backend
        .workspace_roots()
        .map(|roots| roots.into_vec())
        .unwrap_or_default()
}
```

**所以这一步不是「暴露已有实现」，是「让调用方改走 backend」。**
两件事都要做：把方法加进 trait，把 `AgentBridge::workspace_roots`
改成经 `block_on_backend` 调 `self.backend.workspace_roots(...)`。

### 4.2 `change_directory` 分两路

```rust
pub(super) fn change_directory(&mut self, path: PathBuf) {
    self.pending_worktree = None;
    if self.backend.is_remote() {
        // 见 4.2.1：有会话就立刻发，没有就记住等会话建好
    } else {
        // 保持现在的 runtime.set_working_directory
    }
}
```

#### 4.2.1 已决定：**方案 B — 远端只做会话级，无会话时由客户端记住**

`session/working-directory/set` 需要一个 `session_id`
（服务端实现见 `dispatch/sessions.rs:133` 的 `self.known(...)`；
它转到的 `set_session_workspace` 会 `activate_session`，
所以**没有会话时无从应用**）。两种时机分开处理：

| 时机 | 做法 |
| --- | --- |
| 已有会话 | 立刻 `backend.set_working_directory(session_id, path)`，用对端回报的 roots 更新界面 |
| 还没有会话 | 把路径**记在客户端**（`pending_remote_workspace`），**立刻更新界面显示**；会话创建后、回合开始前，用 `set_working_directory` 应用一次 |

「立刻更新界面」是关键：`/cd` 是即时命令，人在远端模式下按了就该看到目录变了，
而不是等一会儿才生效。记住的那个值只影响**本端对这次 `/cd` 之后新建的会话**。

**已决定：这个记住的值放内存**（`AgentBridge` 的字段），不写进配置。

理由：

- 它是「这次我 cd 到这儿」的临时意图，不是部署属性。写进配置后，
  人下次启动会莫名发现新会话开在一个不记得设过的目录。
- 现有的 `pending_worktree`、`pending_permissions` 全是内存态，语义一致。

**持久性后果，必须写进文档**：

| 东西 | 重启服务端后 |
| --- | --- |
| 某个会话自己的工作区 | **保留**——`cwd` 与 `executionRoot` 落在会话记录里（见下表） |
| `pending_remote_workspace`（新会话的默认起点） | **重置**，新会话回到服务端进程的启动目录 |

**注意前提**：会话记录里有 `executionRoot` 是一回事，**重启后能不能读回来**
是另一回事——后者现在坏的，见 `docs/session-recovery.md`。
那份不修，本节说的「会话自己的工作区重启后保留」在协议层拿不到。

会话记录里确实有这两个字段（`crates/kernel/src/service/persistence.rs:411`）：

```rust
cwd: record.lineage.workspace.cwd.clone(),
execution_root: record.lineage.workspace.execution_root.clone(),
additional_roots: record.lineage.workspace.additional_roots.clone(),
```

实测：`/cd /tmp/pd/p2` 之后，会话的 `session-*.jsonl` 里出现
`"executionRoot":"/tmp/pd/p2"`，`cwd` 也从 `/tmp/pd` 变成 `/tmp/pd/p2`。

**但 `B2` 与 `B1` 的差别要说清**：B2 是「有会话时按 `/cd`，也把它记成默认」。
这恰恰让重启后的体验更接近本机：本机 `/cd` 是进程级，重启 TUI 后新会话
回到启动目录——远端的 `pending_remote_workspace` 同理。

**为什么不用 `creating: Option<Vec<Op>>` 那条队列**：那个队列是「命令需要会话才能执行」，
而本机的 `/cd` 不是——它走 `standalone::set_working_directory`
（`crates/agent/src/standalone/mod.rs:222`），是**进程级**的，不碰会话，
注释写明「each session sees them in its next turn's context」。
若远端改成排队，本机立刻生效、远端要等会话，是新的不一致。

**为什么不补一个「进程级远端工作区」的协议方法**：一个 `app-server` 可以服务多个客户端，
谁都能改进程级工作区就会互相干扰——这与删掉 `initialize.cwd` 的判据是同一条。

**因此必须接受的语义差异**（要写进文档，不能假装一致）：

| | 本机（standalone） | 远端 |
| --- | --- | --- |
| `/cd` 改什么 | 进程级工作区，影响所有会话 | 当前会话的工作区；无会话时记住，供之后新建的会话用 |
| 多客户端 | 不适用 | 各自会话各有目录，互不影响 |

这个差异是有意的：远端的工作区是**会话的属性**，本机的是**进程的属性**。

#### 4.2.2 实现要点

- `pending_remote_workspace: Option<PathBuf>` 放 `AgentBridge`，
  与 `pending_worktree`/`pending_permissions` 同一类「记住值，会话建好时应用」，
  参照 `apply_pending_permissions`（`crates/tui/src/agent_bridge/permissions.rs:105`）
  的写法。
- 应用时机：`AgentReply::SessionCreated` 分支
  （`crates/tui/src/agent_bridge/mod.rs:572` 附近，
  它已经在同样的位置调 `apply_pending_permissions`）。
- 切回本机（`/remote local`）或换对端时，这个记住的值要清掉——
  它是**某个对端**的目录，不是本机的路径。

### 4.3 标题栏与状态栏

远端时应显示**对端的**目录。**已查清界面现在读的是什么**：

| 显示处 | 读的字段 | 来源 |
| --- | --- | --- |
| 顶部框的 `directory:` | `ChatWidget.directory`（`chatwidget/replay.rs:64`） | 启动参数，`/cd` 时更新 |
| 状态栏的 `current-dir` | `appearance.directory`（`crates/tui/src/appearance/mod.rs:481`） | 启动参数，**从不更新** |

两个都是从**启动参数**来的，与 backend 无关——所以远端连接后，
它们显示的都是**本机**目录。这正是 `docs/tui-header-stale.md` 3.4 节的另一半。

`workspace_cwd()`（`crates/tui/src/agent_bridge/commands.rs:360`）虽然已经取
`workspace_roots().next()`、而 `Remote::workspace_roots` 问的正是对端，
但**它不参与渲染**——所以「把 trait 暴露出来就自动对」不成立，
还要让界面改读这个值。

**因此 4.3 的正确做法**：

1. 把 `workspace_roots` 提到 `AgentBackend`（4.1 已列）。
2. 界面在远端时用 `workspace_cwd()` 的值渲染，而不是启动参数。
3. `appearance.directory` 与 `ChatWidget.directory` 合一，
   避免两个来源（见 `docs/tui-header-stale.md` 3.4）。

### 4.4 已决定：删掉 `initialize.cwd`

删除以下两处，一并处理：

1. `crates/app-server-protocol/src/payload.rs:11` 的 `pub cwd: String`
   （连同其文档注释「The working directory the runtime opens in」）。
2. `crates/plugin-remote/src/config.rs` 里 `RemoteConfig.cwd` 与
   `REMOTE_CONFIG_KEYS` 的 `"cwd"` 条目，以及 `initialize` 请求里发它的地方
   （`crates/plugin-remote/src/connection.rs` 的 `InitializeParams` 构造）。

连带要清掉的：

- `crates/agent/src/host/descriptors.rs` 里 `remote_option_schema()` 的 `cwd` spec。
- `site/content/docs/config-reference.{mdx,en.mdx}` 的
  `pluginOptions.remote.cwd` 行。
- `site/content/docs/remote-control-protocol.{mdx,en.mdx}` 的 endpoint 表里的 `cwd`。
- `crates/agent/src/host/descriptors/tests.rs` 的
  `a_rows_schema_covers_every_key_its_configuration_reads` 会因
  `REMOTE_CONFIG_KEYS` 变化自动跟随，但 `REMOTE_CONFIG_KEYS` 少一项后
  仍要与 schema 一致——删干净即可。

**注意**：`crates/app-server/src/dispatch/sessions.rs:29` 与
`sessions.rs:158` 里的 `cwd` 是**另一个东西**——
那是 `session/list` 的按目录过滤与会话摘要自己的 `cwd`，
**不要删**。它们与会话记录的工作区有关，与 `initialize` 无关。

判据：一个字段要么实现，要么删除，不能「配了但不生效」。
而「远端进程级工作区」被 4.2.1 明确否决（多客户端互相干扰），
所以这个字段没有实现的可能，只能删。

## 五、验收

1. **单测**：`Remote::set_working_directory` 把路径发给对端并在成功后返回对端 roots。
2. **TUI 实测**（必须做，这是缺陷发现的路径）：
   - 服务端在某目录起 daemon；
   - 客户端 `/remote` 连上、发一条消息建立会话；
   - `/cd /别的目录`；
   - 让对端 `pwd`，**必须是新的对端目录**；
   - 标题栏/状态栏显示的是**对端**路径。
3. 本机（`local` backend）的 `/cd` 行为不变——现有测试必须仍绿。
4. 全量：`cargo fmt --all --check`、clippy `-D warnings`、
   `cargo xtask check`、`cargo test --workspace --all-features`
   （先 `ulimit -n 65535`）。

## 六、文档

修好后需要更新：

- `site/content/docs/remote-control-protocol.{mdx,en.mdx}`：
  远端 `/cd` 的作用，以及下一节「能力边界」写明的信任模型。
- `site/content/docs/config-reference.{mdx,en.mdx}`：
  删掉 `pluginOptions.remote.cwd`（见 4.4）。
- `site/content/docs/terminal-interface.{mdx,en.mdx}`：
  `/cd` 在远端时的行为。

## 七、能力边界：不限工作区范围（已决定，不要加限制）

修复后，**任何能连上 `app-server` 的客户端都能把对端会话的工作区设成服务器上
任意一个存在的目录**。这是**有意保留**的行为，不要加成白名单或范围限制。

### 7.1 实测证据

在协议层直接调用 `session/working-directory/set`：

```
/tmp/ws1/b        -> OK
/etc              -> OK        ← 系统目录同样可以
/nonexistent-xyz  -> ERR path does not exist: /nonexistent-xyz
```

唯一约束是**路径存在且是目录**（`crates/agent/src/workspace_roots.rs:62`
的 `resolved.system().is_dir()` 检查）。没有白名单、没有包含校验、
没有「必须留在原工作区内」的规则。

### 7.2 为什么现在是这样

`resolve_session_workspace`（`crates/agent/src/service/workspace.rs:165`）确实
构造了 `WorkspaceFsPolicy`，看起来像有保护：

```rust
WorkspaceFsPolicy::new(roots.roots().to_vec(), self.workspace.protected_roots())
```

但 standalone 的 `protected_roots()` 返回空
（`crates/agent/src/standalone/workspace.rs:106`）：

```rust
fn protected_roots(&self) -> Vec<PathBuf> {
    Vec::new()
}
```

所以策略是空的，等于不设限。

### 7.3 已决定：不限制

判据：

- **信任边界已经由认证划定。** `app-server` 默认只绑 loopback；
  跨机时要 `--token-env` 或 `--ws-auth`；非 loopback 无认证直接拒绝启动。
  能连上就代表「被允许驱动这个 Agent」，工作区范围不是额外的安全层。
- **加限制会引入新配置、新校验、新失败模式**，而它保护的是一个
  认证已经保护过的边界。按 `AGENTS.md`「不要为假设的误用加复杂度」，
  这属于不该加的那一类。
- 这是**既有语义**，不是本次改造引入的：`session/create` 本就能带任意工作区，
  `session/list` 的 `cwd` 过滤也暗示多工作区共存。
  本次改造只是把已有能力接到了 TUI 上，让人看得见。

### 7.4 但必须写进文档

不限制 ≠ 不说明。`remote-control-protocol.{mdx,en.mdx}` 要写清：

> 能连上的客户端可以设定对端会话的任意工作区，所以 `app-server` 的认证
> 就是权限边界：把它暴露给不该拥有该 Agent 的人，等于交出那台机器上的
> 这些目录。

这样运维知道自己承诺了什么，而不是以为工作区被沙箱限定着。

## 八、与其他交接文档的关系

- `docs/remote-approvals.md`：审批恒拒绝。同类问题（远端路径上配了却不生效）。
- `docs/remote-usage-docs.md`：用法文档与三处文档腐坏。
- `docs/tui-header-stale.md`：顶部 model/directory 不跟着变。

几份可以一起做，也可以分开。**4.1/4.2 与审批改造都要动
`backend` trait 与 `remote` backend**，冲突时以先合入的为准。

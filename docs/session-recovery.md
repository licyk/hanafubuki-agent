# 重启后的会话恢复：读回来，并且能继续说

交给主对话执行。**行为缺陷**，已实测。**作为一个提交完成**：
只做前半部分会留下「能看但不能说」的中间态，那比不修更难排查。

两个部分：

- **第一部分**：让重启前的会话能被读回来（现在 `session/resume` 直接 404）。
- **第二部分**：让它读回来之后**有模型可用**（现在是「看得到、发消息就失败」）。

---

# 第一部分：读回来

## 一、现象

`app-server` 重启之后，之前那些会话在协议层完全不可达：

```
session/resume  { sessionId: 1 }
  -> error: `sessionId`: no session 1 to resume: agent session not found

session/snapshot { sessionId: 1 }
  -> error: `sessionId`: this connection does not drive session 1

hanafubuki-agent --data-dir … resume 1
  -> TUI 起来是个空白新会话，没有接回原来的对话
```

而会话本身**在盘上是好的**：

```
$ hanafubuki-agent --data-dir … sessions list
1  2026-12-08 08:08  deepseek-v4.1-flash  (untitled)

$ ls data/history/active/2026/12/08/
session-2026-12-08T08-08-18-1.jsonl        # cwd 与 executionRoot 都在里面
```

所以这不是数据丢失，是**进程内找不到加载入口**。

## 二、这与「断连后能接回」不是一回事

之前做过并实测过的那条路径是：**进程还活着，连接断了**——
`session/resume` 从进程内的会话恢复，把错过的 `sessionEvent` 补发。
那条是好的。

这次是**进程死了**：所有会话的内存态随进程消失，
而 `resume` 的第一步就要求它在内存里。

两者的区别值得写进文档，否则人会把「重启后接不回」误当成
「断连恢复坏了」。

## 三、原因（已定位）

`crates/app-server/src/dispatch/mod.rs:358` 的 `resume`：

```rust
fn resume(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
    let params: SessionResumeParams = decode(params)?;
    let session_id = AgentSessionId::new(params.session_id);
    // A session this process does not have is the client's mistake...
    let snapshot = self.agent.snapshot(session_id).map_err(|error| {
        RpcError::invalid_params(
            "sessionId",
            format!("no session {} to resume: {error}", params.session_id),
        )
    })?;
```

`self.agent.snapshot` 落到 `crates/kernel/src/service/session/query.rs:7`：

```rust
pub fn snapshot(&self, session_id: AgentSessionId) -> Result<AgentSessionSnapshot, AgentError> {
    self.refresh_session_image_input_capability_blocking(session_id)?;
    let cell = self.session(session_id)?;      // ← 只查内存
```

`self.session` 是 `inner.sessions.get(session_id)`
（`crates/kernel/src/service/persistence.rs:10`）——内存表，没有不从磁盘加载。

## 四、好消息：加载能力已经存在

内核已经有从磁盘恢复会话的完整路径：

`crates/kernel/src/service/session/query.rs:164`：

```rust
pub fn activate_session(&self, session_id: AgentSessionId) -> Result<(), AgentError> {
    self.ensure_session_loaded(session_id, Arc::new(UnavailableRecoveredModel))
}
```

`ensure_session_loaded`（`crates/kernel/src/service/recovery/activation.rs:4`）
做的事正是需要的：内存里没有就 `history_store.load_runtime_state`，
读 `load_latest_model_context`，`validate_persisted_session`，
并按需处理未终结的 turn 与 compaction。

**所以修法是让入口先激活再取快照，不是新写一个加载器。**

## 五、两个入口都要改

### 5.1 `app-server` 的 `session/resume`

`crates/app-server/src/dispatch/mod.rs:358`：

```rust
fn resume(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
    let params: SessionResumeParams = decode(params)?;
    let session_id = AgentSessionId::new(params.session_id);
    // 会话可能只存在于历史存储里（进程重启后）：先让它进内存，并拿到 transport。
    let has_model = self.agent
        .activate_recovered_session(session_id)
        .map_err(|error| RpcError::invalid_params(
            "sessionId",
            format!("no session {} to resume: {error}", params.session_id),
        ))?;
    let snapshot = self.agent.snapshot(session_id) /* ... */;
    /* 其余不变；has_model 决定 setup_needed，见第二部分 */
}
```

### 5.2 facade 的 `open_session`（TUI 的 `resume`）

**这里有一处容易漏**：`open_session` 能从磁盘读到历史，但**不把会话放回内存**。

`crates/kernel/src/service/session/query.rs:251` 的 `open_loaded_session`：

```rust
let (runtime, durable_revision) = match self.snapshot(session_id) {
    Ok(snapshot) => { /* 在内存：正常读 */ }
    Err(AgentError::SessionNotFound) => {
        // 不在内存：直接从历史存储读一份快照
        let persisted = self.inner.history_store.load_runtime_state(session_id)?;
        (persisted_runtime_snapshot(persisted), durable_revision)
    }
```

所以 TUI **能显示历史**，但那个会话没进 `inner.sessions`，
后续 `prompt`、`set_working_directory` 之类带 `known()` 门槛的调用仍然失败。

**不加激活的后果是「看得到、动不了」——界面一切正常，直到第一次发消息才报错。
这比完全看不到更难排查。**

| 入口 | 现状 | 要做的 |
| --- | --- | --- |
| `app-server` 的 `session/resume` | 只查内存，重启后 404 | 先激活 |
| facade 的 `open_session`（TUI `resume`） | 能读历史，但不激活 | 先激活，再读 |

### 5.3 其余方法不需要

`known()`（`dispatch/mod.rs:639`）只查**连接持有表**。
重启后先 `resume`（现在会激活）即可，后续调用就都在内存里了。
**只有「一个连接第一次认领某会话」这个入口需要激活。**

---

# 第二部分：能继续说

## 六、问题

`activate_session` 给恢复的会话一个永远失败的模型端口：

```rust
// crates/kernel/src/service/mod.rs:223
impl ModelPort for UnavailableRecoveredModel {
    fn stream(&self, ..) -> .. {
        Box::pin(async {
            Err(ModelError::InvalidRequest(
                "the recovered session has no available model transport".to_string(),
            ))
        })
    }
}
```

所以**接回后能看历史，第一次发消息就失败**。

## 七、已决定的三级回退

按顺序取，越靠前越优先：

| 级 | 用什么 | 判据 |
| --- | --- | --- |
| 1 | **会话记录里的模型** | `record.settings.config.provider_id` 在 `providers.toml` 里**存在且启用** |
| 2 | **配置的默认模型** | 该会话的 Provider 不在或已禁用时，用 `registry.default_provider_id` |
| 3 | **没有模型** | 默认也没有时，保留 `UnavailableRecoveredModel`，界面提示人选 |

### 7.1 已定的两条判据

- **按 provider 存在与否判定，不探测 token 有效性。**
  探测要发请求，恢复会话不该因为网络或凭据问题失败；
  token 失效会在第一次真实回合时以它自己的错误暴露，那是更准确的位置。
  现成的判定点就是 `resolve_settings_provider`
  （`crates/agent/src/service/provider/resolution.rs:41`）：
  它已经对「不存在」和「已禁用」分别报错。
- **回退不写回会话记录。**
  恢复是「临时给它一个能用的 transport」，不改变会话的身份。
  会话记录里的 `provider_id` / `model` 保持原样，Provider 回来之后仍然用它。
  （先例：`activate_model_session` 里的 `name_model_provider_at` 说明
  「模型端口」与「会话记录的模型」本来就是两层。）

## 八、会话记录里有什么、缺什么

`AgentSessionConfig`（`crates/kernel/src/model/session.rs:8`）存了：

```rust
pub provider_id: String,
pub provider_protocol: ModelApiProtocol,
pub model: String,
// 还有 reasoning_effort、context_window_tokens、compaction_capability 等
```

**够回答「哪个 Provider 的哪个模型」，不够重建 transport**——
缺 `base_url` 与 `credential`，它们住 `providers.toml`。
这是对的：凭据不该进会话历史。

## 九、修法

### 9.1 带 Provider 的激活入口已经存在

`crates/kernel/src/service/session/query.rs:172` 的 `activate_model_session`
接收 `protocol`、`base_url`、`credential`、`headers`、`request_retry_policy`、
`compaction_capability`、`configured_facts`、`session_id`——全是
`providers.toml` 解析出来的东西。

`ResolvedAgentProvider`（`crates/agent/src/service/provider/contracts.rs:114`）
把它们都带着：

```rust
pub(crate) struct ResolvedAgentProvider {
    pub definition: AgentProviderSettings,   // base_url、protocol
    pub credential: Option<String>,
    pub headers: Vec<ModelHeader>,
    pub policy: ResolvedModelPolicy,
}
```

而 `self.resolve_provider(provider_id)`
（`crates/agent/src/service/provider/resolution.rs:30`）一步取到它。

### 9.2 门面层加「按需恢复」的方法

在 `crates/agent/src/service/history.rs` 的 `activate_session` 旁边：

```rust
/// Loads `session_id` and gives it a transport: its own Provider when that
/// one still exists, the configured default otherwise, `false` when there is
/// neither — the session loads with no model and the interface asks a person
/// to choose one.
pub async fn activate_recovered_session(
    &self,
    session_id: AgentSessionId,
) -> Result<bool, AgentError>   // true: 有模型端口
```

流程：

1. 从历史存储读 `record.settings.config`（`load_runtime_state` 已经能读）。
2. 试 `self.resolve_provider(&config.provider_id)`——
   **成功就是第 1 级**（`resolve_settings_provider` 已判定存在且启用）。
3. 失败则取 `registry.default_provider_id` 再 `resolve_provider`——
   **成功就是第 2 级**。
4. 都失败：`activate_session`（无模型）+ 返回 `false`，这是第 3 级。

### 9.3 第 3 级的「提示用户选择模型」

**这个状态在界面里已经有表达，不要新造。**

- 协议层：`create_unconfigured_session`（`crates/kernel/src/service/session/create.rs:64`）
  就是「没有模型会话」，它也用 `UnavailableRecoveredModel`。
- 界面层：`SessionOpened.setup_needed`（`crates/tui/src/chatwidget/replay.rs:57`）
  已经把「还不能开始」传给了界面。

**但要与 `docs/tui-setup-flow.md` 的结论对齐**，否则两份会打架：

那个文档把「没 Provider」与「有 Provider 没模型」拆成了两个判断，
并且规定**后者不弹设置页，只在主界面给一条提示**。所以：

| 恢复时的状态 | 界面该做什么 |
| --- | --- |
| 一个 Provider 都没有 | 进主界面 + 提示去配 Provider（**不是**直接弹 Providers 页，如果 `tui-setup-flow` 已合入） |
| 有 Provider、没模型 | 进主界面 + 提示用 `/model` 选，或去设置中心 |

也就是说，**`setup_needed` 这个字段在 `tui-setup-flow` 之后要被拆成两个**
（`provider_missing` / `model_missing`）。第 3 级要传的是「哪种缺失」，
不是一个笼统的 `true`。

**实施顺序上这是一条硬约束**：`tui-setup-flow` 先合入，本节的第 3 级
才有所指；反过来做会得到「恢复会话时又被弹到 Providers 页」。

`open_loaded_session`（`query.rs:251`）构造 `AgentSessionOpenResult` 时，
`setup_needed` 由调用方决定——确认它在该为真的两种情况下确实为真；
如果不是，这里要补。

---

# 验收

## 一、第一部分

1. **实测（必须）**：
   - 起 `app-server`，建会话、跑一个回合；
   - `daemon stop` 再 `daemon start`；
   - `session/resume {1}` → **成功**，返回 snapshot 与历史事件；
   - `hanafubuki-agent --data-dir … resume 1` → **TUI 显示原对话**，不是空白新会话。
2. **协议层单测**：先 `create` 一个会话并落盘，重启一个 `AppServer`
   （新实例、同一数据目录），`resume` 能拿回它。
3. **不破坏既有语义**：进程活着时 `resume` 仍然只做「接管 + 补发」，不重复加载。

## 二、第二部分（三级回退）

4. **第 1 级**：建会话用 `provider-A` 的 `model-X`，重启，`resume`，
   发一条消息 → **用的是 `model-X`**，且会话记录未变。
5. **第 2 级**：同上，但重启前把 `provider-A` 从 `providers.toml` 删掉（或禁用），
   `resume` 后发消息 → 用默认 Provider 的模型成功，
   **会话记录仍是 `provider-A` / `model-X`**。
6. **第 3 级**：`providers.toml` 里一个 Provider 都没有，
   `resume` → 界面显示「要先选模型」（`setup_needed`），**不是**发消息才报错。
7. **不探测 token**：把 `provider-A` 的 token 改成无效值，
   `resume` 仍走第 1 级（不因凭据降级），直到第一次真实回合才报凭据错误。

## 三、全量

8. `cargo fmt --all --check`、clippy `-D warnings`、`cargo xtask check`、
   `cargo test --workspace --all-features`（先 `ulimit -n 65535`）。

---

# 文档

- `site/content/docs/app-server.{mdx,en.mdx}`：`session/resume` 现在也从
  历史存储加载进程不认识的会话；写清三级回退，以及「没有模型时界面提示选择」。
- `site/content/docs/remote-control-protocol.{mdx,en.mdx}`：区分
  「连接断了」与「进程重启了」两种恢复。
- `site/content/docs/recovery.{mdx,en.mdx}`（如果它讲会话恢复）：同样的三级回退。

---

# 边界

- **不要**把解析出的模型写回会话记录（第七节已定）。
- **不要**在恢复路径上发网络请求探测凭据（第七节已定）。
- **不要**为「没有模型」新增界面状态——`setup_needed` 已经够了。
- **不要**只做第一部分：那会留下「能看但不能说」的中间态。

---

# 与其他交接文档的关系

- `docs/remote-workspace.md`：工作区。本文修的 `resume` 是它
  「远端 `/cd` 之后会话记忆」能跨重启保留的前提——
  没有本文，会话记录里的 `executionRoot` 读不回来。
- `docs/remote-approvals.md`：审批。
- `docs/tui-header-stale.md`：顶部显示。
- `docs/remote-usage-docs.md`：用法文档。

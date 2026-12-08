# 首次使用的设置流程：设好 Provider 之后不该再弹设置页

交给主对话执行。**体验缺陷**，已实测复现。

## 一、现象

两件事被同一处判据混在一起：

**场景 A（真的一次都没配过）**：没有 Provider。启动 TUI → 进 Providers 设置页。**这是对的。**

**场景 B（配了 Provider，但还没选模型）**：已有默认 Provider、`modelPolicy.model` 为空。
启动 TUI → **仍然进 Providers 设置页**。这就是问题：

```
# providers.toml 里已有一个默认 Provider，但 modelPolicy.model 是空的
$ hanafubuki-agent providers list
model: (none)
p1 Test Provider (default)  Responses  https://api.example.com/v1  token: set

$ hanafubuki-agent          # TUI
  Settings › Providers          ← 又进设置页了，但 Provider 已经配好了
  › Test Provider     default ›
    + Add a Provider
```

人在 Providers 页里根本没有可做的事——Provider 已经在那儿了。
他要的是**选一个模型**，而模型在 `/model` 或全局设置里，不在 Providers 页。

更糟的是：从这里退出去、发一条消息，`send_user_message`
（`crates/tui/src/chatwidget/input_flow.rs:66`）会**再次**弹设置页，
连消息一起扣下。人会觉得「配好了却怎么也进不去」。

## 二、原因（已定位）

判据是一个 OR，把两种不同的缺失合并了。

`crates/tui/src/agent_bridge/commands.rs:30`：

```rust
pub(crate) fn setup_needed(registry: &AgentProviderRegistrySnapshot, model_override: bool) -> bool {
    registry.default_provider_id.is_none()
        || (!model_override && registry.model_policy.model.trim().is_empty())
}
```

两个条件各自意味着完全不同的补救动作：

| 缺失 | 该去哪修 |
| --- | --- |
| 没有默认 Provider | **Providers 设置页**（加一个） |
| 有 Provider 但没选模型 | **`/model` 选一个**，或全局设置的模型策略 |

但 `setup_needed: true` 只会导向 `open_setup`（`chatwidget/commands.rs:122`）：

```rust
pub(super) fn open_setup(&mut self) {
    self.app_event_tx
        .send(AppEvent::Workspace(WorkspaceEvent::OpenSettings {
            target: Some(commands::PROVIDERS.name.to_string()),   // 永远去 Providers
            record: None,
        }));
}
```

于是「缺模型」被当成「缺 Provider」处理。

### 2.1 三个触发点都用同一个 `setup_needed`

| 位置 | 行为 |
| --- | --- |
| `chatwidget/replay.rs:102` | 会话打开时 `if self.setup_needed { self.open_setup(); }` |
| `chatwidget/input_flow.rs:66` | 发消息时 `if self.setup_needed && !self.session_open` → 扣下消息、弹设置页 |
| `chatwidget/welcome.rs:14,18` | `setup_needed` 为真时不显示欢迎页 |

所以改判据要三处一起看，但**只有前两处需要区分**（第三处只要「还不能开始」就够）。

## 三、代码自己已经承认这种状态是合法的

`crates/config/src/providers/mod.rs:39`，`AgentModelPolicySettings.model` 的注释：

```rust
/// The model to run. Empty until one is chosen; a conversation may be
/// created in that state, but it cannot admit a turn.
```

**「没有模型时可以建会话，只是不能开始回合」——这是设计允许的状态**，
不是需要拦截的错误。所以正确做法是：让它进主界面，在**回合**被拒绝的地方
给出提示，而不是在入口把人挡回设置页。

## 四、修法

### 4.1 把判据拆成两个

`crates/tui/src/agent_bridge/commands.rs:30` 附近，保留一个 `setup_needed`
（真的什么都缺）并新增一个「只缺模型」的判断：

```rust
/// 一个 Provider 都没有：唯一能修的地方是 Providers 设置页。
pub(crate) fn provider_missing(registry: &AgentProviderRegistrySnapshot) -> bool {
    registry.default_provider_id.is_none()
}

/// 有 Provider，但没有可用的模型：该去 `/model` 选一个。
pub(crate) fn model_missing(
    registry: &AgentProviderRegistrySnapshot,
    model_override: bool,
) -> bool {
    !provider_missing(registry)
        && !model_override
        && registry.model_policy.model.trim().is_empty()
}
```

`setup_needed` 可以保留为两者的 OR 供「能不能开始」这类问题使用，
但**导向设置页的那个分支只应该看 `provider_missing`**。

### 4.2 两处触发点分开处理

**会话打开时**（`chatwidget/replay.rs:102`）：

```rust
if provider_missing {
    self.open_setup();               // 保持今天的行为
} else if model_missing {
    // 进主界面，给一条提示，不弹页面
    self.add_info_message(MODEL_NOT_CHOSEN.to_string());
}
```

**发消息时**（`chatwidget/input_flow.rs:66`）：

```rust
if provider_missing && !self.session_open {
    /* 现状：扣下消息、弹 Providers 页 */
} else if model_missing && !self.session_open {
    // 已决定：放行。消息照常提交，回合准入时由内核拒绝，
    // 它自己的错误是准确的告知，UI 不再拦一层。
}
```

**已决定：放行**（理由见第七节）。

### 4.3 提示文案该说什么

**运行时界面只有英文，不要写中文文案**——这个项目没有做 i18n
（`crates/tui/` 里没有任何中文 UI 字符串，只有测试夹具里的 CJK 字符）。
站点文档是中英双语，但那是文档的事，与界面文案无关。

界面文案：

```rust
"No model is chosen yet. Pick one with `/model`, or set the model policy in \
 the settings center."
```

两句话对应两条真实的路径，不要只说一句——因为「设置中心里的模型策略」
是持久配置（影响之后新建的会话），`/model` 是当前会话的选择，
两者用途不同。

### 4.4 欢迎页也要放行

`chatwidget/welcome.rs:14,18` 现在用 `setup_needed` 决定是否显示欢迎页。
「只缺模型」时应该显示（人已经在主界面了），所以这里换成 `provider_missing`。

## 五、远程模式与内嵌模式

判据读的是 `AgentProviderRegistrySnapshot`，与 backend 无关，所以
**本机与远端走同一条逻辑**——远端连上之后，如果对端没配模型，同样应该
进主界面提示，而不是把客户端弹到对端的 Providers 页。

内嵌模式（宿主自己画界面）不受影响：`setup_needed` 是 TUI 的字段
（`chatwidget/mod.rs:131`），不是协议的一部分。但 `SessionOpened.setup_needed`
（`crates/tui/src/agent_bridge/replay.rs:30` 附近）会跨层传递——
确认它在「只缺模型」时是 `false`，否则宿主也会以为要先配 Provider。

## 六、验收

1. **场景 A 不变**：完全没有任何 Provider，启动 → **进 Providers 设置页**（今天的行为）。
2. **场景 B 修好**：有默认 Provider、`modelPolicy.model` 为空，启动 →
   **进主界面**，并显示 `No model is chosen yet. Pick one with `/model`, or set the
   model policy in the settings center.`
3. **场景 B 发消息**：在这个状态下发一条消息 → 不再弹 Providers 页；
   **消息照常提交**，回合由内核拒绝（第七节已定）。
4. **配好之后完全安静**：有 Provider 且有模型，启动 → 无提示、无设置页。
5. **远程**：连一个「有 Provider、没模型」的对端，行为与场景 B 一致。
6. 全量：`cargo fmt --all --check`、clippy `-D warnings`、`cargo xtask check`、
   `cargo test --workspace --all-features`（先 `ulimit -n 65535`）。

## 七、已决定：放行

**「只缺模型」时发消息，消息照常提交。**

回合准入时由内核拒绝（`AgentModelPolicySettings.model` 的注释说
「cannot admit a turn」），它自己的错误是准确的告知。

理由与 `AGENTS.md`「不要为假设的误用加复杂度」一致：
内核已经明确拒绝这种回合，UI 再拦一层是把同一条规则实现两遍。
而且人已经在主界面看到「还没有选择模型」的提示了，再扣消息是重复告知。

**实现上要清掉的一处**：`input_flow.rs:66` 现在对 `setup_needed` 扣消息，
拆开后「只缺模型」不再进那个分支，消息自然落到正常的提交路径——
不需要额外的放行代码，**只要不拦**。

代价是历史里会多一条失败的回合。这是可接受的：它如实记录了
「人发过这句话，当时没有模型」。

## 八、文档

- `site/content/docs/terminal-interface.{mdx,en.mdx}`：首次使用的三种状态
  （无 Provider / 有 Provider 无模型 / 齐全）各自的行为。
- `site/content/docs/configuration.{mdx,en.mdx}` 或
  `config-reference`（模型策略一节）：`modelPolicy.model` 为空意味着什么。

## 九、与其他交接文档的关系

- `docs/session-recovery.md`：恢复会话的 `setup_needed`（第 9.3 节）
  与本文同源——那条要求「没模型时 `setup_needed: true` 让界面提示」，
  而本文正是把「提示」与「弹 Providers 页」分开。
  **两份的实施顺序**：先本文（把两种缺失拆开），
  再做 `session-recovery.md`，否则那份的「提示」会被本文修掉的
  「强制弹设置页」吞掉。

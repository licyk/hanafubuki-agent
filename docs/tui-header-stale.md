# TUI 顶部的 model 与 directory 不跟着变

交给主对话执行。**行为缺陷**，已实测复现。

## 一、现象

### 1.1 切模型：顶部不变，状态栏会变

启动 TUI，新建会话后 `/model` 选 `glm-5-turbo`：

```
实测（200x50 终端）：

╭──────────────────────────────────────────────────╮
│ >_ hanafubuki-agent (v0.17.0)                    │
│                                                  │
│ model:     deepseek-v4.1-flash                   │   ← 没变
│ directory: /root/code_workspace/hanafubuki-agent │
╰──────────────────────────────────────────────────╯

状态栏：
  Main agent · glm-5-turbo · ~/code_workspace/hanafubuki-agent   ← 变了
```

同一屏上两处 model 不一致，人无法判断当前到底用的是哪个。

### 1.2 `/cd`：顶部与状态栏都不变

```
/cd /tmp  →  历史里提示 "Working directory changed to /tmp"
但顶部仍是：
│ directory: /root/code_workspace/hanafubuki-agent │
状态栏的 current-dir 也仍是 ~/code_workspace/hanafubuki-agent
```

`/cd` 确实执行成功了，只是显示没跟上。

## 二、原因（已定位到行）

顶部那个框是 `SessionHeaderHistoryCell`（`crates/tui/src/history_cell/mod.rs:285`），
内部是一个 `LiveCell<SessionHeader>`，字段是
`version` / `model` / `directory` / `update_notice`。

**它在会话打开时被创建一次，之后再没有人更新它。**

### 2.1 model 不变

`crates/tui/src/chatwidget/commands.rs:187` 的 `TurnUpdate::ModelChanged` 分支：

```rust
TurnUpdate::ModelChanged(model) => {
    self.session_open = true;
    self.setup_needed = false;
    self.appearance.values_mut().model = model.clone();   // 只更新状态栏
    self.sync_status_line();
    let changed = /* ... */;
    self.add_to_history(history_cell::new_info_event(changed, None));  // 只加一条历史
    /* 没有碰 self.session_header */
}
```

### 2.2 directory 不变

`crates/tui/src/chatwidget/commands.rs:277` 的 `TurnUpdate::Session` 分支：

```rust
if let Some(directory) = reply.working_directory() {
    self.directory = directory.display().to_string();
}
```

更新的是 `ChatWidget.directory`，注释还写着「the next session's header names
the new directory」——**即它明确只影响下一个会话的头部**，当前头部不动。

### 2.3 头部与外观唯一的联动

`crates/tui/src/chatwidget/appearance.rs:24` 的 `apply_appearance` 只做了
`UpdateNotice` 一件转发：

```rust
if let (AppearanceEvent::UpdateNotice(notice), Some(header)) = (&event, &self.session_header) {
    header.set_update_notice(notice.clone());
}
```

所以「只更新状态栏不更新头部」不是疏忽，是这条链路从来没建立。

## 三、修法

`SessionHeaderHistoryCell` 已经是 `LiveCell`（可变），只缺 setter 与调用点。

### 3.1 给头部加两个 setter

`crates/tui/src/history_cell/mod.rs`，与现有的 `set_update_notice` 并列：

```rust
pub(crate) fn set_model(&self, model: String) {
    self.content.update(|header| header.model = model);
}

pub(crate) fn set_directory(&self, directory: String) {
    self.content.update(|header| header.directory = directory);
}
```

（照 `set_update_notice` 的现有写法；`LiveCell::update` 已有。）

### 3.2 两个更新点各加一行

```rust
// commands.rs:187 的 ModelChanged 分支
self.appearance.values_mut().model = model.clone();
if let Some(header) = &self.session_header {
    header.set_model(model.clone());
}

// commands.rs:277 的 Session 分支
if let Some(directory) = reply.working_directory() {
    let directory = directory.display().to_string();
    self.directory = directory.clone();
    if let Some(header) = &self.session_header {
        header.set_directory(directory);
    }
}
```

### 3.3 还要检查的另外两处

同类的「值变了但头部没跟」可能还有：

- `TurnUpdate::EffortChanged`（推理强度）——头部不显示它，但**如果将来显示**要记得加；
- `/clear`、`/new` 之后头部会重新创建（`replay.rs:62`），那条路本身是对的。

### 3.4 状态栏的 current-dir 为什么也没变

**已查清，原因是两个 `directory` 字段，不是一个。**

| 字段 | 谁在用 | `/cd` 后 |
| --- | --- | --- |
| `ChatWidget.directory`（`chatwidget/mod.rs:65`） | 传给下一个会话的头部 | 被更新（`commands.rs:277`） |
| `appearance.directory`（`crates/tui/src/appearance/mod.rs:481`） | **状态栏的 `current-dir`** | **从不更新** |

`appearance.directory` 只在构造时由启动参数给定（`interface.rs:171` 的
`Appearance::new(&preferences, options.directory.clone())`），
整个 `crates/tui/src/chatwidget/` 里没有任何地方在 `/cd` 之后改它——
没有 setter，也没有 `appearance.apply` 转发。

所以状态栏不是「没触发重绘」，而是**读的就是另一个从未变过的值**。

修法：要么让 `ChatWidget.directory` 成为唯一来源（状态栏改读它），
要么在 `/cd` 时同时更新 `appearance.directory`。
**前者更好**：一个值只有一个来源，不会再分叉。

## 四、本地模式与远程模式

两处显示**走的是同一条路**，所以修一次两种模式都对：

| | 本地 | 远程 |
| --- | --- | --- |
| model 来源 | `TurnUpdate::ModelChanged` | 同一个 `TurnUpdate`（backend 的 `set_session_model` 回报） |
| directory 来源 | `Session::working_directory()` | 同一个 `TurnUpdate::Session` |

**但远程有一个额外前提**：远端的 `/cd` 与 directory 显示本身就还没接通，
见 `docs/remote-workspace.md`。那份文档的 4.1/4.2 合入后，
`TurnUpdate::Session(DirectoryChanged)` 才会带对端路径过来，
本文的 3.2 才能把它显示出来。

**顺序建议**：先做 `docs/remote-workspace.md` 的 backend 接线，
再做本文的两行 setter 调用——否则远程 `/cd` 即使界面更新了，
更新的也是本机路径（错误的值）。

model 那一半与远程无关，可以先做。

## 五、验收

1. **实测（必须，这是缺陷发现的路径）**：
   - 启动 TUI，新建会话，`/model` 切到另一个模型 → **顶部与状态栏的 model 一致**；
   - `/cd /tmp` → **顶部与状态栏的 directory 都变成 `/tmp`**；
   - 在 200x50 与 80x24 两种尺寸下都看一遍（头部框有宽度限制，
     `SESSION_HEADER_MAX_INNER_WIDTH = 56`，长路径会被截断，确认不会溢出）。
2. **快照测试**：`crates/tui/src/history_cell/tests.rs` 已有
   `SessionHeaderHistoryCell` 的测试（第 81、92 行附近），加一个
   「setter 之后渲染出新的 model/directory」的用例。
3. 全量：`cargo fmt --all --check`、clippy `-D warnings`、
   `cargo xtask check`、`cargo test --workspace --all-features`
   （先 `ulimit -n 65535`）。

## 六、注意：改完要触发一次重绘

头部框渲染在**历史**里（`add_to_history` → `AppEvent::InsertHistoryCell`），
不是每帧重绘的浮层。`LiveCell::update`
（`crates/tui/src/history_cell/live.rs:33`）只做两件事：

```rust
pub(crate) fn update<R>(&self, change: impl FnOnce(&mut C) -> R) -> R {
    let mut state = self.state.write();
    state.revision = state.revision.wrapping_add(1);   // 让缓存失效
    change(&mut state.cell)
}
```

`revision` 被 `HistoryCell::revision()`（`history_cell/mod.rs:326`）读到，
用来让「上一版布局不重用」——**它不让界面重画**。

所以改完之后要自己请求一帧。两条路：

- 在 `ModelChanged` / `Session` 分支里调用 `self.frame_requester.schedule_frame()`
  （`chatwidget/mod.rs:578` 有现成用法）。
- 或复用 `sync_status_line()`，确认它内部会请求重绘。

**先看 `set_update_notice` 的先例**：它被 `apply_appearance` 调用，
而后者紧接着调 `sync_status_line()`——那次调用就是重绘的来源。
照这个模式加，行为才一致。

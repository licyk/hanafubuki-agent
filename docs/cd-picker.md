# `/cd` 的路径选择器

交给主对话执行。**新功能**（不是缺陷修复），依赖 `docs/remote-workspace.md`
先落地。

## 一、要解决的问题

`/cd` 现在只接受一个路径字符串：

```rust
// crates/tui/src/commands/cd.rs:29
fn dispatch(context: &mut CommandContext<'_>, args: &str) {
    match expand_home(args.trim()) {
        Some(path) => context.session_call(SessionCall::ChangeDirectory(path)),
        None => context.add_to_history(history_cell::new_error_event(..)),
    }
}
```

三个体验问题：

1. **不带参数 = 回 home**，不是「让我选」——人想换目录时只能手输。
2. **路径要猜**：输错就报错，而错误来自服务端（`path does not exist`），
   往返一次才知道。
3. **远端模式下更糟**：对端的目录树人看不见，路径基本靠记。

目标：`/cd` **不带参数时打开路径选择器**，浏览、选择，再切换。
带参数时保持今天的行为（脚本化与熟练用户仍走那条路）。

## 二、基础设施已经齐了（这是好消息）

不需要新协议、不需要新 UI 组件。

| 需要什么 | 已经有什么 |
| --- | --- |
| 列目录（本机/远端都行） | `AgentBackend::list_directory`（`backend/mod.rs:279`），local 与 remote 都已实现（`backend/remote/mod.rs:380` 转 `fs/list`） |
| 可搜索的列表选择器 | `ListSelectionView`（`bottom_pane/list_selection_view/mod.rs:87`），`is_searchable` 已支持 |
| 命令里打开选择器 | `CommandContext::show_selection_view`（`bottom_pane/mod.rs:302` 的 `show_command_selection_view`） |
| 工作区根 | `workspace_roots`（见 `remote-workspace.md` 4.1，要提到 backend） |

`list_directory` 的现成用法可以照抄 —— 侧边栏文件树就是这么做的：

```rust
// crates/tui/src/agent_bridge/sidebar_files.rs:139
let entries = backend.list_directory(session, path).await.map(|entries| {
    entries.into_iter().map(|(path, directory)| { /* … */ })
});
```

注释写得很清楚：「The directory is the driven Agent's, so a peer's is listed
from the peer.」——**这正是「根据本地/远程去工作」需要的语义，已经在了。**

## 三、设计

### 3.1 两种入口，一个选择器

```
/cd            → 打开选择器（从当前工作目录开始）
/cd /some/path → 保持今天的行为，直接切（成功就切，失败就报错）
```

**为什么不把带参数也改成打开选择器**：脚本、`/cd ~`、以及熟练用户都是
「我知道要去哪」，多一次交互是倒退。而且现有测试断言了带参数的行为。

### 3.2 选择器长什么样

复用 `ListSelectionView`，每一项是一个条目：

| 条目 | 说明 |
| --- | --- |
| `..` | 上一级；已在根目录时不显示 |
| `<子目录>/` | 该目录下的子目录，按名字排序 |
| **「Use this directory」** | 选中当前浏览的目录（等价于 `/cd <当前>`） |

**只列目录，不列文件**——`/cd` 只接受目录，列文件只会让人误选。

标题带当前路径，例如 `Choose a directory — /root/project`，
这样人随时知道自己在哪一层。

### 3.3 本地与远端的差别（这是设计的核心）

**代码上不该有分支**——`backend.list_directory(session, path)` 已经按
`is_remote()` 分好路了。选择器只做一件事：拿条目、显示、把选中的路径交回去。

真正要注意的只有三点：

1. **路径是哪个机器的**。远端时，`/root/project` 是**对端**的路径。
   选择器标题要标明来源，与审批浮层同样的道理
   （`remote-approvals.md` 7.2 第 3 条：用 `backend.label()`）。
2. **从哪开始浏览**。用 `workspace_cwd()` 而不是本机 cwd——
   远端时后者是本机路径，浏览会得到「目录不存在」。
   这条**依赖 `remote-workspace.md` 4.3**（让界面读 backend 的目录）。
3. **不需要会话也能浏览**。`list_directory` 收 `Option<AgentSessionId>`，
   传 `None` 时由后端决定根；本机与远端都支持。

### 3.4 选择之后的动作

选中走已有的 `SessionCall::ChangeDirectory(path)`，与手输无异。
**不要**在选择器里直接调 `backend.set_working_directory`——
命令层的 `on_reply`（`commands/cd.rs:59`）负责报告新目录与
`PROJECT_NOTE`，绕过它会少掉那些提示。

## 四、已查清：`list_directory` 只列工作区内的目录

**这决定了选择器能选什么，必须写进文档。**

`fs/list`（`crates/app-server/src/dispatch/manage.rs:218`）转
`browse_workspace_directory`（`crates/agent/src/workspace_browser.rs:36`），
后者建一个策略再解析路径：

```rust
// workspace_browser.rs:25
fn browser_policy(&self, session: Option<AgentSessionId>) -> Result<WorkspaceFsPolicy, String> {
    let roots = match session {
        Some(session) => self.session_workspace_roots(session)?,
        None => self.workspace_roots()?,
    };
    WorkspaceFsPolicy::new(roots.into_vec(), self.workspace.protected_roots())
}
```

而 `resolve_browser_path`（`crates/workspace-fs/src/policy.rs:113`）明确拒绝
工作区外的路径：

```rust
if !self.is_within_workspace(&resolved) {
    return Err(WorkspaceFsError::InvalidRequest(
        "file is outside the conversation workspace".into(),
    ));
}
```

**所以选择器的能力边界是：能在工作区内浏览与选择，不能浏览工作区外。**

这不是缺陷，是两个不同的问题被混淆了：

| 操作 | 能力 |
| --- | --- |
| **列一个目录的内容**（选择器需要） | 只在工作区内 |
| **把会话的工作区换成某个路径**（`/cd` 要做） | 接受任意存在的目录（见 `remote-workspace.md` 第七节） |

### 4.1 因此交付范围收窄，且要如实说明

- **选择器按「工作区内浏览」交付**：标题写清范围，
  例如 `Choose a directory within the workspace — /root/project`。
- **换到工作区外仍走手输** `/cd /abs/path`——那条路服务端接受。
- 界面上**不要**用选择器假装能选任意目录，否则人会在找
  `/etc` 的时候发现它不在列表里，却不知道为什么。

### 4.2 如果将来要放开，那是一处独立的设计

要放宽就得回答「谁被允许浏览这台机器的哪些目录」——
这与 `remote-workspace.md` 第七节「不限工作区范围」是**不同的问题**：
那里说的是「设成什么」，这里是「能看见什么」。

**不在本次范围内。** 本次只做工作区内，并把边界写明。

## 五、验收

1. **本机**：`/cd` 打开选择器，显示当前目录的子目录；进一层、退回一层、
   选「Use this directory」都能正确切换，历史里出现 `Working directory changed to …`。
2. **远端**：连上对端后 `/cd`，列出的是**对端**的目录（用一个与
   本机不同的目录树验证，比如本机没有的 `/opt/peer-only`）。
3. **标题标明来源**：远端时选择器标题带 `backend.label()`。
4. **带参数不变**：`/cd /tmp` 与 `/cd ~` 行为与今天一致，现有测试不改。
5. **空目录**：只有 `..` 与「Use this directory」，不崩。
6. **权限不足的目录**：列不出来时给出可读的错误，不是空白列表。
7. 全量：`cargo fmt --all --check`、clippy `-D warnings`、`cargo xtask check`、
   `cargo test --workspace --all-features`（先 `ulimit -n 65535`）。

## 六、边界

- **不要**改协议：`fs/list` 与 `session/working-directory/set` 都够用。
- **不要**在选择器里做路径校验（存在性、可写性）——服务端已经校验，
  选择器只提供「能看见的选项」。
- **不要**把带参数的 `/cd` 也改成弹选择器。
- **不要**只为本地实现：`list_directory` 已按 backend 分路，用它的那一条即可。

## 七、与其他交接文档的关系

- **`docs/remote-workspace.md` 是前置**。它让远端 `/cd` 真的改对端、
  让 `workspace_cwd()` 反映对端。没有它，这个选择器在远端会
  从一个错的目录开始浏览、把结果应用在本机。
- `docs/remote-approvals.md` 的 7.2 第 3 条给出了同样的「标明来源」做法，
  两份应保持一致的措辞（`backend.label()`）。

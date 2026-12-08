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

## 二、大部分基础设施已经在了

UI 与命令层不用新建，**只有一处要加：列目录的方法**（见第四节）。

| 需要什么 | 现状 |
| --- | --- |
| 可搜索的列表选择器 | **已有**：`ListSelectionView`（`bottom_pane/list_selection_view/mod.rs:87`），`is_searchable` 已支持 |
| 命令里打开选择器 | **已有**：`CommandContext::show_selection_view`（`bottom_pane/mod.rs:302` 的 `show_command_selection_view`） |
| 列工作区内的目录 | **已有**：`AgentBackend::list_directory`（`backend/mod.rs:279`），但**限工作区内**，选择器不能用 |
| 列任意目录 | **要加**：新方法，见第四节 |

「按 backend 分路」的模式可以照抄——侧边栏文件树就是这么做的：

```rust
// crates/tui/src/agent_bridge/sidebar_files.rs:139
let entries = backend.list_directory(session, path).await.map(|entries| {
    entries.into_iter().map(|(path, directory)| { /* … */ })
});
```

注释写得很清楚：「The directory is the driven Agent's, so a peer's is listed
from the peer.」——**这正是「根据本地/远程去工作」需要的语义**，
新方法照这个模式写一遍即可。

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

**代码上不该有分支**——backend 的方法已经按 `is_remote()` 分好路
（本机的列 `fs::read_dir`，远端的发 `fs/*` 请求）。选择器只做一件事：
拿条目、显示、把选中的路径交回去。

真正要注意的只有三点：

1. **路径是哪个机器的**。远端时，`/root/project` 是**对端**的路径。
   选择器标题要标明来源，与审批浮层同样的道理
   （`remote-approvals.md` 7.2 第 3 条：用 `backend.label()`）。
2. **从哪开始浏览**。用 `workspace_cwd()` 而不是本机 cwd——
   远端时后者是本机路径，浏览会得到「目录不存在」。
   这条**依赖 `remote-workspace.md` 4.3**（让界面读 backend 的目录）。
3. **浏览与会话无关**。新方法只收一个 `path`，不收 `sessionId`——
   它回答的是「这个目录里有什么」，与哪个会话无关。
   （这也是它与 `list_directory(session, path)` 的一个区别。）

### 3.4 选择之后的动作

选中走已有的 `SessionCall::ChangeDirectory(path)`，与手输无异。
**不要**在选择器里直接调 `backend.set_working_directory`——
命令层的 `on_reply`（`commands/cd.rs:59`）负责报告新目录与
`PROJECT_NOTE`，绕过它会少掉那些提示。

## 四、必须新增一个「浏览任意目录」的方法

现有的 `list_directory` **只列工作区内的目录**，选择器不能复用它。

### 4.1 为什么复用不行

`fs/list`（`crates/app-server/src/dispatch/manage.rs:218`）转
`browse_workspace_directory`（`crates/agent/src/workspace_browser.rs:36`），
它建一个策略再解析路径（`workspace_browser.rs:25` 的 `browser_policy`），
而 `resolve_browser_path`（`crates/workspace-fs/src/policy.rs:113`）明确拒绝
工作区外的路径：

```rust
if !self.is_within_workspace(&resolved) {
    return Err(WorkspaceFsError::InvalidRequest(
        "file is outside the conversation workspace".into(),
    ));
}
```

这个限制**是对的**，但它服务的是另一个用途：会话文档与侧边栏文件树
（`sidebar_files.rs:139` 调 `list_directory`）——那个树只该显示你项目里的
文件，否则读文档时会翻到整台机器。

**选择器是另一种用途**：它要回答「把工作区换成哪」，而
`/cd /abs/path` 本来就能换成任意存在的目录（`remote-workspace.md` 第七节）。
能去却看不见路，是割裂。

真实场景：服务器在 `/tmp` 起，用户的项目在 `/root/project`。
`/cd /root/project` 能成功，但选择器列不出它——人在界面上找不到自己的项目。

### 4.2 新方法

**加一个新的门面方法，只列举目录，不受工作区限制：**

```rust
// crates/agent/src/workspace_browser.rs
/// 列出一个目录里的子目录，不受工作区限制。
///
/// 只用于「选一个目录」（`/cd` 的选择器）。会话文档与侧边栏仍走
/// [`Self::browse_workspace_directory`]，那个刻意限制在工作区内。
pub fn list_directories(&self, path: &Path) -> Result<Vec<AgentWorkspaceEntry>, String>
```

实现要点：

- **保留 `ensure_unprotected`**：受保护目录仍然拒绝。
  （现状：`protected_roots()` 在 standalone 下返回空，
  见 `crates/agent/src/standalone/workspace.rs:106`——见 4.4。）
- **只返回目录**，不返回文件：`/cd` 只接受目录，列文件只会让人误选。
- **绝对路径直接采用**：`join_request` 对绝对路径是「原样使用」
  （`crates/foundation/src/paths/resolved.rs:118`），不会拼到工作区根下面。
- 读不出的子项（权限、消失的符号链接）跳过，不让一个坏条目遮住兄弟——
  与 `browse_workspace_directory` 同样的处理（`workspace_browser.rs:49`）。

### 4.3 协议层：加新方法，不给 `fs/list` 加参数

**已决定：新开一个方法**，例如 `fs/list-directories`，而不是给 `fs/list`
加 `scope` 参数。

| 做法 | 问题 |
| --- | --- |
| `fs/list` + `scope: workspace\|any` | 一个方法两套权限语义，侧边栏有误传的机会 |
| **新方法** | 协议多一项，但语义单一，将来宿主的文件选择器也能用 |

请求体可以沿用 `FsListParams` 的 `{ path }`（`sessionId` 不需要——
这个操作与会话无关），应答沿用 `FsListResult`。

客户端侧：`RemoteAgentService` 加一个方法，`backend/local.rs` 与
`backend/remote/mod.rs` 各实现一次，与其它 `fs/*` 调用同样的形状。

### 4.4 这件事不新增权限，要写清楚

放宽之后，选择器能浏览 `/root`、`/etc`、别人的 home。
但这**不是新开的门**：

1. `/cd /etc` 本来就能成功——服务端接受任意存在的目录。
2. `protected_roots()` 现在是空的（`standalone/workspace.rs:106`），
   所以「受保护目录」这层目前也不拦任何东西。

这与 `remote-workspace.md` 第七节的决定是同一条：
**能 `set` 到哪，就该能 `see` 到哪。** 选择器列出 `/etc` 只是让已有能力可见。

**文档要如实写**：能连上的客户端可以浏览并设定对端机器上的任意目录，
所以 `app-server` 的认证就是权限边界。

### 4.5 侧边栏不动

**不要**顺手把 `browse_workspace_directory` 也放宽——侧边栏该只显示
会话工作区内的文件，那是正确的默认。两个用途、两条路径。

## 五、验收

1. **本机**：`/cd` 打开选择器，显示当前目录的子目录；进一层、退回一层、
   选「Use this directory」都能正确切换，历史里出现 `Working directory changed to …`。
2. **远端**：连上对端后 `/cd`，列出的是**对端**的目录（用一个与
   本机不同的目录树验证，比如本机没有的 `/opt/peer-only`）。
3. **标题标明来源**：远端时选择器标题带 `backend.label()`。
4. **带参数不变**：`/cd /tmp` 与 `/cd ~` 行为与今天一致，现有测试不改。
5. **空目录**：只有 `..` 与「Use this directory」，不崩。
6. **权限不足的目录**：列不出来时给出可读的错误，不是空白列表。
7. **工作区外可达**（这次改动的核心）：服务器的工作区在 `/tmp/…`，
   项目在 `/root/project`；
   - 选择器**能浏览到 `/root`** 并列出 `project`；
   - 选中它之后，历史里出现 `Working directory changed to /root/project`；
   - 让对端 `pwd`，返回 `/root/project`。
8. **侧边栏没被放宽**：同一个 `/root/project` 会话里，侧边栏文件树
   **仍只显示工作区内的条目**——两个用途两条路径，互不影响。
9. **单测**：`list_directories` 能列出一个工作区外目录的子目录；
   同一个目录 `browse_workspace_directory` 仍然拒绝（证明两条路径确实分开）。
10. 全量：`cargo fmt --all --check`、clippy `-D warnings`、`cargo xtask check`、
   `cargo test --workspace --all-features`（先 `ulimit -n 65535`）。

## 六、边界

- **不要**放宽 `browse_workspace_directory`：侧边栏与文档浏览的
  「只显示工作区内」是正确的默认。新方法是**另一条路**，不是替换。
- **不要**给 `fs/list` 加 `scope` 参数——见 4.3，语义会混。
- **不要**在选择器里做路径校验（存在性、可写性）——服务端已经校验，
  选择器只提供「能看见的选项」。
- **不要**把带参数的 `/cd` 也改成弹选择器。
- **不要**只为本地实现：新方法在 `local` 与 `remote` 两个 backend 都要有，
  与其它 `fs/*` 调用同样的形状。

## 七、与其他交接文档的关系

- **`docs/remote-workspace.md` 是前置**。它让远端 `/cd` 真的改对端、
  让 `workspace_cwd()` 反映对端。没有它，这个选择器在远端会
  从一个错的目录开始浏览、把结果应用在本机。
- `docs/remote-approvals.md` 的 7.2 第 3 条给出了同样的「标明来源」做法，
  两份应保持一致的措辞（`backend.label()`）。

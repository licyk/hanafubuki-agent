# 交接任务总览

本目录下的文档是**临时工作计划**（`AGENTS.md` 允许存在，完成后删除）。
每一份是一个独立可交付的改动，都定位到了具体代码行、都经过实测复现。

## 一、这些缺陷的共同来源

不是六个互不相干的 bug。它们集中来自 2026-12 那一批 `remote` 与 `daemon`
改造（`feat(auth)` / `feat(socket)` / `feat(daemon)` / `feat(sdk)` /
`feat(remote)`）：**能力建起来了，语义与显示没跟上**。

具体分成三类：

| 类别 | 表现 | 文档 |
| --- | --- | --- |
| **远端语义没接线** | 配置项或命令存在，但没接到对端 | `remote-approvals`、`remote-workspace` |
| **状态变了显示不跟** | 界面读的是快照，值变了不刷新 | `tui-header-stale` |
| **两种缺失被合并处理** | 一个 OR 判据导向了错误的补救路径 | `tui-setup-flow` |

第四类是纯文档：`remote-usage-docs`。

读懂这个分类比逐份读更有用——同类缺陷的修法往往相似。

## 二、七份文档

### 行为缺陷

| 文档 | 缺陷 | 规模 |
| --- | --- | --- |
| [`tui-setup-flow.md`](tui-setup-flow.md) | 配好 Provider 后仍强制弹 Providers 设置页；`setup_needed` 把「没 Provider」与「没模型」混成一个 OR | 小：拆判据 + 三处触发点 |
| [`tui-header-stale.md`](tui-header-stale.md) | 切模型、`/cd` 后顶部框的 model/directory 不更新（状态栏会更新） | 小：两个 setter + 两行调用 |
| [`session-recovery.md`](session-recovery.md) | 服务端重启后会话接不回；接回后也没模型可用 | 中：两个入口 + 三级回退 |
| [`remote-workspace.md`](remote-workspace.md) | `[pluginOptions.remote] cwd` 配了不生效；远端 `/cd` 改的是本机 | 中：backend trait + 分两路 |
| [`remote-approvals.md`](remote-approvals.md) | 远端审批永远自动拒绝，人看不到审批框 | 大：`ApprovalDecider` 要改异步 |

### 新功能

| 文档 | 内容 | 规模 |
| --- | --- | --- |
| [`cd-picker.md`](cd-picker.md) | `/cd` 不带参数时打开路径选择器，避免手输与猜路径；按 backend 自动在本机/对端的目录树里工作，**可浏览工作区外** | 中：新增 `fs/list-directories` + `ListSelectionView` |

### 纯文档

| 文档 | 内容 |
| --- | --- |
| [`remote-usage-docs.md`](remote-usage-docs.md) | 补一份实际可用的 remote 上手说明；修正三处文档腐坏（`?token=` 已删除、`mode` 少列 `socket`、「读循环保持服务」与审批实现不符） |

## 三、实施顺序

有两条硬依赖，其余互不影响。

```
1. tui-setup-flow          ← 必须最先
     ↓
2. session-recovery        ← 依赖 1，见下

3. tui-header-stale 的 model 一半   ← 与 remote 无关，可随时做
4. remote-workspace
     ↓
5. tui-header-stale 的 directory 一半  ← 依赖 4，见下
     ↓
6. cd-picker               ← 依赖 4 与 5

7. remote-approvals        ← 独立，但工作量大
8. remote-usage-docs       ← 独立，纯文档
```

### 3.1 为什么 `tui-setup-flow` 必须最先

`session-recovery` 的第 9.3 节要求「恢复时没有模型 → `setup_needed: true`
让界面提示人选」。而 `tui-setup-flow` 修的正是「`setup_needed` 一真就把人
弹到 Providers 页」。

如果先做 `session-recovery`，「提示」会被「强制弹设置页」吞掉——
恢复会话时又被弹到 Providers 页，等于缺陷没修。

### 3.2 为什么 `tui-header-stale` 的 directory 一半依赖 `remote-workspace`

顶部显示的是 `TurnUpdate::Session(DirectoryChanged)` 带来的路径。
在 `remote-workspace` 之前，远端 `/cd` 改的是**本机**目录，
所以即使界面更新了，更新的也是错的路径。

**model 那一半没有这个依赖**（`TurnUpdate::ModelChanged` 与 backend 无关），
可以先做。

### 3.3 为什么 `cd-picker` 依赖前面两步

选择器从「当前工作目录」开始浏览。在 `remote-workspace` 之前，`/cd` 改的是
本机目录；在 `tui-header-stale` 之前，界面显示的是启动参数。
两者都没修时，远端的选择器会从一个**本机路径**开始浏览，
然后把结果应用在**本机**——看不出错，但完全不对。

### 3.4 两处代码冲突

`remote-workspace` 的 4.1/4.2 与 `remote-approvals` 都要改
`crates/tui/src/agent_bridge/backend/` 的 trait 与 `Remote` backend。
**冲突时以先合入的为准**，后者 rebase 时补上方法即可。

## 四、每份文档的共同结构

为了可以直接执行，每份都包含：

1. **实测现象** —— 是什么、怎么复现（多数附终端输出）。
2. **原因** —— 具体到文件与行号，不是猜测。
3. **修法** —— 要改哪几处，关键设计取舍。
4. **验收** —— 可执行的证据，不是「看起来对」。
5. **已定的决定** —— 交接前已经定案的取舍，**照做，不必再选**。

凡是标「已决定」的，都不要重新讨论。

**所有设计决定都已定案，没有遗留的待定项。**

### 4.1 最近定案的一组：远端审批的能力声明

这三条曾经是未定的，现已定案（详见 `remote-approvals.md` 第七节）。
**关键前提**：TUI 连着对端时，审批要弹出来让人按键、提问也要问到人——
不是全都拒绝。`RejectAll` 只是「没有人在看」时的兜底。

| # | 决定 | 判据 |
| --- | --- | --- |
| 1 | `user_questions` 默认 `false`，**TUI 的实例声明 `true`** | 提问不被回答会**取消整个回合**；有 UI 才声称能答 |
| 2 | `approval_requests` 不再由配置固定，**跟着决策器走** | 少一个可能与实际不符的状态；拒绝在服务端本地完成，少一次往返 |
| 3 | 浮层**标注这是对端的**，用 `backend.label()` 拼进标题 | 不改公共 `ApprovalRequest` 类型；人要知道那是另一台机器上的命令 |

## 五、已被实测确认的现状

这些是写文档时的实测结果，可作为修完后的对照：

| 事实 | 证据 |
| --- | --- |
| 远端 `session/working-directory/set` 能切到任意存在的目录（含 `/etc`） | 协议层调用；只拒「路径不存在」 |
| 远端新会话的默认工作区是**服务端进程的启动目录** | daemon 在 `/tmp/nw` 起，新会话 `cwd` 是 `/tmp/nw`，与客户端配置无关 |
| 会话的工作区落盘（`cwd` + `executionRoot`），但重启后读不回来 | 记录里有字段；`session/resume` 报 `agent session not found` |
| 有默认 Provider、`modelPolicy.model` 为空时，启动仍进 Providers 页 | TUI 实测 |
| 切模型后状态栏变、顶部不变 | TUI 实测，两者显示不同型号 |
| 运行时界面是纯英文，无 i18n | `crates/tui/` 无中文 UI 字符串 |

## 六、不变量

所有改动都要满足：

- **本机行为不能被远端改动牵连**。远端 `/cd`、远端审批都要先判 `backend.is_remote()`。
- **默认拒绝不能被削弱**。`RejectAll` / `DismissAll` 是无人值守客户端的默认；
  改造只是让「能提供真决策器」成为可能。
- **不探测外部状态**。恢复会话不探测 token 有效性、不因网络失败而降级。
- **不加白名单类限制**。远端工作区范围已明确不限制（见 `remote-workspace.md` 第七节）。
- **界面文案只有英文**。
- **不为「没有模型」新造界面状态**——`setup_needed` 已经够了。

## 七、验证

每份文档的验收节都写了它自己的检查。共同的收尾是：

```sh
cargo fmt --all --check
RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo xtask check
ulimit -n 65535 && cargo test --workspace --all-features
```

`ulimit` 那条不是形式：默认 1024 个文件描述符会让全量测试大量
`Too many open files` 失败，那不是回归。

涉及站点的改动另需 `bun run format:check:site`。

## 八、完成后

按 `AGENTS.md`：本目录是临时计划，**工作完成后整份删除**。
设计变化要落到站点文档（`site/content/docs/`，中英各一份），
而不是留在 `docs/` 里。

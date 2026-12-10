# apply_patch 与 Codex 对齐分析及实施计划

对照版本为 hanafubuki-agent `ac2c9428` 与相邻 Codex 工作树 `e03a04055117b7b24c7a49e1007b9172b5e6c54f`。目标是对同一个入口、同一补丁、相同权限及初始文件，得到相同的准入结果、执行顺序、最终字节、失败阶段和已发生的改动。模型直接调用和模型通过 shell 调用以 **Codex Agent** 为准，独立补丁命令以 **Codex standalone** 为准。二者共用补丁语言及执行器，预检契约有区别。

## 从用户示例定位根因

设 `a` 内容为 `A\n`，`b` 为 `B\n`。以下补丁应成功，最终只有 `a`，字节为 `43 0a`。若仅想保留 `b` 的原文字，可把删除和新增的两行换成上下文行 ` B`。单独一个没有 chunk 的 `Move to` 在参考版本中会被解析器拒绝。

```diff
*** Begin Patch
*** Delete File: a
*** Update File: b
*** Move to: a
@@
-B
+C
*** End Patch
```

Codex 的 `verify_apply_patch_args` 用每个文件头的**主路径**作为 changes 的键。这里键是 `a` 和 `b`，第二个操作的目的地是 `Update` 的字段。审批收集源和目的地，执行时重新解析原补丁，按书写顺序删除 `a`、写入新的 `a`、删除 `b`。显示成功摘要时，移动项使用目的地。本项目的 `claim_patch_path` 把主路径和移动目的地都插入同一个 `HashSet<PathKey>`，在准备阶段便返回 `a patch may affect each resolved path only once`。即便只删掉这处判重，第二个操作仍拿着删除之前的 `TargetPlan::Existing(a)`，`write_file` 会再次验证过期身份。因此需要同时修改准备和执行。[Codex 预检](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/src/invocation.rs#L172) · [Codex 执行](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/src/lib.rs#L438) · [本项目准备](../crates/workspace-fs/src/resolver/patch_plan.rs) · [执行](../crates/workspace-fs/src/service/patch_execute.rs) · [写文件](../crates/workspace-fs/src/service/write.rs)

## 当前行为与实测

在 Linux 临时目录中，将探针链接到当前 checkout 编译的 `workspace-fs` 和 `approval`，经 `prepare → authorize → execute` 运行每个补丁；文件对比使用字节。以同一输入从 stdin 调用本机 Codex CLI 0.175.0 附带的 standalone 作独立交叉检查。该已安装程序与参考 checkout 的构建来源未作等同；下表的 **Codex Agent** 列依据固定版本的 handler、verifier 和执行器源码得出。参考 checkout 的离线构建缺少锁定的 crossterm Git 依赖。实施时须用固定提交构建双入口基准。[本项目服务](../crates/workspace-fs/src/service/mod.rs) · [Codex Agent 入口](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/core/src/tools/handlers/apply_patch.rs#L594) · [Codex CLI 入口](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/src/standalone_executable.rs)

| 补丁及初始条件 | 本项目服务实测 | Codex Agent | Codex standalone 实测 |
| --- | --- | --- | --- |
| 删 a，再将 b 更新并移到 a | 准备失败，两个文件原样保留 | 成功，只剩新 a | 同 Agent |
| b 更新并移到已存在的 a，再删 a | 准备失败 | 成功，两者均消失 | 同 Agent |
| b、c 各更新并移到同一个 a | 准备失败 | 按顺序成功，a 是第二次写入的内容 | 同 Agent |
| a 更新后移到 b，再 Update b 的共有上下文 | 准备失败 | 预检能在旧 b 上匹配，执行在新 b 上匹配并保留上一步移动的内容 | 同 Agent |
| 删 a，再 Add 同名 a | 准备失败 | 两个主路径相同，预检拒绝，a 原样保留 | 成功，a 为新内容 |
| Add 覆盖非 UTF-8 目标；文本 b 更新并移到非 UTF-8 目标 | 两种均成功 | 均成功，无法完整表示旧内容时差异记录标为不精确 | 均成功 |
| Delete 源字节为 `ff fe fd` | 成功 | 预检要读取 UTF-8 原文，失败，文件保留 | 成功 |
| Update 或 Update + Move 的源不是合法 UTF-8 | 两者均拒绝，源文件未改 | 读取源时拒绝 | 两者均拒绝 |
| 合法 UTF-8 的源含 NUL，追加一行；或 Add 内容含 NUL | 前者报 BinaryFile，后者报内容不能含 NUL | 均成功，保留 `00` 字节 | 均成功 |
| 仅写 Update 和 Move to 两个头 | 拒绝空更新 | 拒绝空更新 | 拒绝空更新 |
| 输入含有效位置的 Environment ID | 未知文件操作 | 解析后按已绑定执行环境选择或报错 | 可解析，在该进程的工作目录执行 |

二进制支持的边界是**哪一步需要把哪些字节解码为文本**。Codex 的 `read_file_text` 只做 UTF-8 解码，U+0000 合法。Add 的新内容以及 Update 的匹配内容来自文本补丁；旧目标可以是任意字节。standalone 删除任意字节文件时尽力收集旧文本，即使收集失败仍可删除；Agent 的 Delete 在准入阶段就需要旧文本。因此严格对齐也包含一项收紧，即 Agent 对非 UTF-8 Delete 的行为。任意二进制负载的逐字节编辑、Git binary patch、Base64 替换及无 chunk 的二进制重命名都没有对应的 Codex 补丁语法。原样移动、删除这类文件在本项目已有 `move_path`、`delete_path`。文件内容的 NUL 与操作系统路径中的 NUL 必须分别处理。[Codex 文本读取](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/file-system/src/lib.rs#L691) · [Codex 对非文本目标的测试](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/src/lib.rs#L1355) · [本项目内容校验](../crates/workspace-fs/src/resolver/prepare.rs)

还验证了两种 Linux 文件系统差异。在临时目录创建指向普通文件 b 的符号链接 a，直接 Delete a 后，本项目删除了 b，留下悬空的 a；Codex standalone 删除了 a，保留 b。把 a、b 换成同一文件的两个硬链接后，更新 a 只改变本项目的 a；Codex standalone 的两个名字均读到新内容。这两类差异都无法在补丁语法层修复。对于“移到 b、再更新 b”的顺序用例，令 a 为 `x\na\n`、b 为 `x\nb\n`，第一步将 a 的第二行改成 `moved` 并移到 b，第二步把 b 首行改为 `new`。实测 standalone 最终只有 `b = new\nmoved\n`，复用预检时算好的输出会错误地还原第二行。

另外重放了参考 checkout 的全部 **25 个**场景。本项目有 24 个最终文件树与参考 fixture 的预期一致，独立命令为 25 个。唯一差异是 `015_failure_after_partial_success_leaves_changes`，先 Add，再 Update 一个不存在的文件。standalone 保留首次创建的文件，Agent 预检整个补丁并在首次写入前拒绝。现有 25 个场景检查最终文件树，没有断言退出状态，也没有覆盖本次报告的路径复用或含 NUL 的文件。[场景与参考输出](https://github.com/openai/codex/tree/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/tests/fixtures/scenarios) · [上游断言](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/tests/suite/scenarios.rs) · [本项目预检测试](../crates/workspace-fs/tests/contracts.rs)

## 还需对齐的实现面

| 实现面 | 当前差异及设计决定 |
| --- | --- |
| 工具输入与解析 | 单环境 freeform Lark 文件逐字相同，继续支持本项目 Provider 的 JSON `{"patch":"…"}` 降级。Codex 运行时解析宽于模型语法，例如空 Add 和 EOF heredoc。使用同一个解析状态机服务完整补丁和流式预览，保留原始行顺序及 chunk 编号。增补可选环境头、空值/重复/位置错误的诊断；多环境才公布对应 Lark 分支。 |
| 文本匹配 | 两边都已实现精确匹配、行尾空白、首尾空白、Unicode 标点回退、上下文游标、EOF、同位置插入和换行保留。以结果字节和错误位置比对，保留现有 TUI 实际落点。复用或移植参考算法前，用含重复行、空行、CR、CRLF、混合行尾和无末尾换行的输入锁定结果。 |
| 准入与路径 | Agent 预检逐个查看**执行前**的源文件，用工作目录下解析得到的主路径判重；目的地只参加审批和后续写入。一个稍早 hunk 创建的文件未必能成为通过预检的源。Codex 的操作路径与实际授权目标区分存放，本项目提前 canonicalize 容易把链接本身和指向的文件混为一谈。本地的路径身份、受保护目录、工作区外审批与沙箱继续由共享边界负责。 |
| 执行与故障 | 本项目先为所有操作算好新内容，执行时再整批校验，并在单文件写入前复核。Codex 每个 hunk 读取当时的源，依次执行；部分成功后若失败，返回已提交的差异及精确性。移动先写目的地再删除源，删除源失败时目的地可能已经改变。预检产生的是审批依据，不能直接充作最终写入或完成回执。 |
| 链接、权限与文件属性 | Codex standalone 默认允许跟随链接；Agent 由实际沙箱路径决定，原本需要沙箱而此次绕过时禁止沿链接操作。删除文件项、覆盖链接目标、目录及悬空链接要分开验证。本项目原子替换写入在上述硬链接用例中已出现差异。还需对照权限位、只读文件及目录项身份。按固定版本实际文件系统后端对照，在 patch 专用文件操作中解决，不全局修改导出、普通写入或通用路径类型。 |
| 返回值与预览 | Codex 使用有序的已应用 delta，记录被覆盖文本、移动源/目的地和失败前缀；旧文本不可读可以令 `exact=false`，不会单因拿不到预览导致本可成功的覆盖失败。本项目成功结果主要是 `added/modified/deleted` 与每文件的 `hunk_starts`，失败在插件层转成字符串；流式预览是截取完整行、临时补 End Patch 后重解析。要区分拟议改动和已落盘改动，TUI、远程事件及历史重放共用同一结果。 |
| 工具、shell 与独立入口 | Codex 为直接工具、受识别的 shell 调用、独立命令分别选择准入；`apply_patch`、`applypatch`、受支持的引号/heredoc 和可识别的工作目录形式都应分入口测试。本项目有模型工具和普通命令执行入口，需补对等的调用识别、独立命令及环境选择，不能依赖远端机器碰巧安装了 Codex，也不能从远程 TUI 的本地工作目录取文件。 |

参考源码：[语法与环境字段](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/src/parser.rs) · [流式解析](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/src/streaming_parser.rs) · [匹配及替换](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/src/file_update.rs) · [沙箱与差异记录](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/core/src/tools/runtimes/apply_patch.rs#L198) · [链接测试](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/tests/suite/no_follow.rs)。本项目：[解析和匹配](../crates/workspace-fs/src/patch.rs) · [路径解析](../crates/workspace-fs/src/resolver/paths.rs) · [审批动作](../crates/workspace-fs/src/resolver/canonical.rs) · [发布](../crates/workspace-fs/src/atomic_write.rs) · [插件工具](../crates/plugin-workspace-fs/src/tool.rs) · [预览](../crates/plugin-workspace-fs/src/presenter.rs)。

## 分阶段实施与提交

1. **建立双入口对照用例。** 固定上述 Codex SHA；将上游 fixture 随测试收录并按项目贡献规则保留 Apache-2.0 出处。独立运行参考命令与实际 `parse → verify → apply` Agent 路径，记录矩阵预期，仓库日常测试用已审阅的预期，无需相邻 checkout、网络或真实模型。现有可以通过的用例先入库，待修的回归断言随各修复提交。每个用例对比是否准入、失败发生在何时、退出/工具状态和最终文件字节，涉及链接时还检查目录项及其目标。
2. **统一解析、字节处理和诊断。** 在 `workspace-fs` 内复用固定版本的解析、匹配与文件行尾处理，或保留经同一组测试证明等价的实现。移除 patch 读原像和生成内容时额外的 NUL 否决；合法 UTF-8 只在需要文本的边界解码一次。Add 或 Move 覆盖旧目标时只为差异展示尽力读取旧文本。Agent Delete 预检与 standalone Delete 采用各自的读取契约。错误应指出操作、补丁行号或源路径以及读取失败原因。审计 patch 经过的路径长度限制与审批摘要长度，消除只因呈现上限或自定长度而拒绝 OS 可处理路径的情况；完整授权目标仍参与签名。通用 `WriteFile` 的 1 MiB 上限当前没有作用于 patch，无需为本任务改动其他工具。
3. **重写预检与有序执行的连接。** 把原始补丁/有序 hunks、仅用于 Agent 预检的主路径索引、以及供审批的全部受影响路径分开。移除把目的地算作主路径的 `claim_patch_path` 规则。比较主路径时遵循上游工作目录及平台路径语义，授权身份仍走 foundation。审批前只读取，不创建父目录。执行时按序重新取得每步的源、目的和父目录，以当时内容匹配 chunk；允许同一批准补丁自己造成的存在性和身份变化。去掉依赖整批冻结输出的重复检查；将本项目确需的授权身份比对留在批准边界，不能把补丁之外的新目标视作已获准。对真实操作者在等待审批时替换文件、与同一补丁已成功写过该文件分别验收，保留已有身份和权限检查的测试。以示例、反序、多个移动共用目的地、移入已有文件再作为后续源、同主路径重复及先创建后引用区分两种入口。对自移动、路径别名和交换按上游顺序实测，不自行加入拒绝或同时重命名规则。
4. **对齐文件系统效果和失败回执。** 把已成功的操作按顺序累积；若之后失败，返回错误和已完成的部分。覆盖首次写失败、创建父目录后失败、目的地写成功而源删除失败，以及内容变化导致后续 chunk 匹配失败。将入口的链接策略传至元数据查询、读、写、删各步；在隔离目录中测试普通链接、父目录链接、断链、硬链接、目录和操作期间路径被更换。保留服务端取消、审批与受保护根目录契约，沿用已有写入故障注入。验证文件树、已知差异、精确标志及摘要 A/M/D，移动摘要使用目的地。
5. **接入插件、shell、独立命令和执行环境。** 模型 freeform 和 JSON 两路进入同一 Agent 预检；受支持的 shell 形式复用相同的审批、hooks、执行器、沙箱及失败回执，区分普通 shell 命令、隐式补丁、不可识别组合和受支持的别名。独立命令通过同一底层执行器支持一个 UTF-8 参数或 stdin、当前目录以及参数错误的退出码，与受管 Agent 调用分开。核对 Linux/macOS 与 Windows 的 shell 形式和辅助程序的安装/发布路径。解析环境头后，绑定到服务端实际拥有且本回合可用的执行环境；单环境默认使用该环境，多个环境按上游要求显式选择，未知 ID 或 hook 改到另一环境须报错。多个 workspace root 不等于多个执行器。测试远程 TUI 使用另一台机器上的同名路径、嵌入宿主选择工作区、插件不可用和权限拒绝的情况。[Codex shell 识别](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/apply-patch/src/invocation.rs#L107) · [别名准入测试](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/core/tests/suite/apply_patch_system_aliases.rs) · [本项目执行插件](../crates/plugin-execution/src/tool.rs)。
6. **接通呈现、回放与正式文档。** 同一个解析器产生流式预览和审批 diff；最终结果依据实际执行记录。保留已有的流式预览开关、默认三行编辑展示、Show detail 和实际落点行号，展示目标覆写与部分成功；对 NUL 做可读显示，保留文件原始字节。覆盖分片切在头、路径或行尾、取消、重连和历史重放，预览自身不得写文件。终端和 CLI 对 A/M/D、移动目的地及失败原因使用与入口相符的摘要；嵌入/协议保持类型化结果。只为模型可见变化定向更新请求 golden。同步中英文工具、权限、嵌入、CLI 与终端参考及移植来源，完成验收后移除此临时文档。[现有工具说明](../site/content/docs/tools.en.mdx) · [显示契约](../site/content/docs/plugin-rules.en.mdx) · [移植来源规则](../site/content/docs/contributing.en.mdx)。

## 最终验收

- 模型直调、JSON 降级、受支持的 shell 包装走同一服务端权限路径。用户示例一次批准完成，无须拆成两次工具调用；受保护路径或被拒绝的批准不产生写入。远程、嵌入以及非交互 `exec` 的文件和结果均可核实。
- 对两个 Codex 入口分别运行 25 个场景及上表的交叉矩阵，再加匹配、行尾、异常 I/O、链接和混合操作。比较文件名、字节、失败前缀及摘要，而不把“双方都报错”当成相等。特别验证 `015`、相同主路径、非 UTF-8 删除这三组入口差异。参考 checkout 无法构建时要标出未证实项，不能只靠 standalone 结果签收 Agent 等价性。
- 按阶段运行 `cargo test -p hanafubuki-agent-workspace-fs --all-features`、`cargo test -p hanafubuki-agent-plugin-workspace-fs --all-features` 和所改执行/CLI/TUI/跨进程套件。最终执行 `cargo fmt --all --check`、`RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`cargo xtask check`、`cargo test --workspace --all-features` 及正式站点检查。平台专有用例按 Linux、Windows、macOS 实际结果记录。

# TUI 移植计划：命令报告、左侧 Command Center 与工具输出

状态为待实施。分析基线为本仓库 `49b81973` 和相邻 `../codex` 的 `e03a040551`。本文中的设置键、组件名和阶段是拟议设计。实施时每个阶段单独提交；全部验收后将用户可见行为写入双语正式文档，移除本计划。

## 用户最终会看到什么

- 输入 `/status`、`/context` 等查询命令，原地打开可关闭的独立信息面板。点击分类或用键盘切页，在正文滚动或整页翻阅，底部始终可见当前可用的操作。关闭后回到原草稿和阅读位置，多次查询不会向聊天记录追加报表。
- `/agents` 打开左侧 Command Center。宽屏可一边查看任务、一边编辑当前对话；窄屏由焦点决定显示哪一侧。左右侧栏可以同时存在，展开、收起和反向切换均有过渡。
- 工具显示有两个独立设置。默认沿用现有的工作中输出；可选将相邻的同类调用压成一行。默认在进入最终回答时收起该回合的工具输出，点击或按快捷键可展开，仍能查看改动、完整命令和已收到的全部输出。
- 主界面、命令报告、Command Center、选项卡、菜单及确认框使用一致的选中填充、焦点、分隔和状态颜色。终端配色能力、语法高亮主题以及用户指定的状态行色仍分别生效。

## 源码对照

| 范围 | Codex 的实现 | 本项目的接入点与差异 |
| --- | --- | --- |
| 分类报告 | `SlashCommand::Status` 调用 `show_status`，可单独异步刷新配额。`StatusReport::tabs` 生成 Overview、Configuration、Session；`StatusView` 在 composer 区托管，按宽度排版字段、选中和复制值，固定页脚从 list keymap 取提示。`Viewport` 根据字段 ID 和占据的行区间定位。 | `AgentCommand::Status/Context` 已能读服务器数据，`chatwidget/commands.rs` 将回包变成 history cell。应提取字段和宽度相关的行生成器，给 `BottomPaneView` 一个通用报告实现。Codex 此视图主要实现键盘处理；本次需补齐页签命中、滚轮和页脚操作，不应只搬渲染代码。 |
| Command Center | `app/conversation_workspace.rs` 持有打开状态、焦点、偏好宽度及动画进度；`owned_transcript.rs` 绘制实际区域，`app/agent_center/` 负责列表、过滤、细节及帮助。默认左栏 36 列、间隔 2 列、对话至少 48 列；总宽达到 86 列才分栏，拖动时左栏最低 24 列。窄屏显示拥有焦点的一侧。 | `AgentsCenter` 已有分组、过滤、状态、选择、搜索、快捷键、鼠标和读任务；`open_agents_center` 当前进入整屏并优先截获输入。现有右侧栏已有 `PaneMotion`（180 ms，约 16 ms 一帧），分栏阈值 100，主区至少 64、侧区至少 36。移植的是宿主布局、交互和视觉，沿用同一份列表和服务器操作。 |
| 工具分组 | `ActivityGroup<T>` 保留有序成员与详情位置。`app/activity_groups.rs` 按 call ID 补全在途调用，并在历史分页边界验证同回合、成员相邻后拼接。`transcript_view/turn_details.rs` 则在全屏会话表面建立行投影，有工具标签、展开目标和回合边界。 | 本项目已有 `ToolCallCell`、12 类 `ToolGroup`、实时与回放合并、逐调用输出及 disclosure。当前 Exploration 的连续读取可共享行，其他组可显示多行；普通 `exec_command` 和补丁有专门呈现。本次默认必须保留这一基线。“分组关”不能解释为拆开旧组。 |
| 总结时机 | Codex 的 `collapse_turn_details` 接入 owned transcript；投影结合最终消息阶段、完成分隔及在途工具，按顺序还原原始资料，Find 和 scrollback 有自己的显示路径。 | 本项目事件和历史已有 `AgentMessagePhase`、message ID、turn ID、结束原因；TUI 映射将文本增量简化为字符串，完成更新也丢掉阶段。需把已有信息沿实时与回放路径送到投影，并分别处理有阶段和无阶段的 Provider。 |
| 风格 | `style.rs` 提供 ChatGPT Blue 200（`#63A8F8`）、浅色选中填充 Blue 100（`#A4CDFB`）、对比度与状态语义；picker 和 UI tree 使用同一套颜色意图，后者还读取语法主题。 | 当前 `style.rs` 中重点色是 Cyan，用户消息及计划块用默认样式，选中标签用白色反显。`terminal_palette.rs` 已有 16/256/真彩色能力判断和近似映射，尚未读取终端默认前背景色。应先扩展共享样式，再替换各表面。 |

**可复查的源码**

- Codex 分类与导航。[命令分派](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/chatwidget/slash_dispatch.rs) · [状态数据](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/status/card.rs) · [面板](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/chatwidget/status_view.rs) · [字段导航](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/chatwidget/status_view/navigation.rs)
- Codex 布局、活动与配色。[左右布局](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/app/conversation_workspace.rs) · [Command Center 列表](https://github.com/openai/codex/tree/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/app/agent_center) · [动画](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/app/pane_motion.rs) · [分页拼组](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/app/activity_groups.rs) · [回合折叠](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/transcript_view/turn_details.rs) · [语义样式](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/style.rs)
- 本项目界面边界。[命令表及回包路由](../crates/tui/src/commands/mod.rs) · [聊天命令更新](../crates/tui/src/chatwidget/commands.rs) · [底部视图契约](../crates/tui/src/bottom_pane/bottom_pane_view.rs) · [现有中心宿主](../crates/tui/src/app/workspace/agents.rs) · [现有右栏布局](../crates/tui/src/app/workspace/panes/mod.rs) · [设计约束](../site/content/docs/terminal-interface.en.mdx)

## 命令输出盘点与去向

注册表基线共 **60 个主命令、5 个显式别名**。应沿三条路径逐一核对：命令模块同步输出，bridge 的 `TurnUpdate/SessionReply` 在 chatwidget 落地，以及 App 级的剪贴板、设置、维护和工作区回调。仅搜索 `commands/*::add_to_history` 会漏掉 `/status`、无参数 `/remote` 等。下表按**一次调用的输出**分流，同一命令可以同时有浏览、操作和执行结果。

| 命令或分支 | 现在的行为 → 拟议呈现 |
| --- | --- |
| `/status`、`/context` | 两者都追加专门的 history cell。状态分“概览 / 配置 / 会话”，展示现有会话状态、Provider、模型与窗口来源、权限、工作区、Advisor 和用量；上下文分“请求 / 构成 / 缓存”，区分实际请求与预估、Provider 上报与本地估计、会话累计与本次用量。没有数据时沿用可解释的空态。 |
| `/compression`、`/compression cache`、`/recap` | 将压缩状态和缓存置于同一报告的两页，参数决定初始页。摘要独立成页，保留 Markdown、空摘要和长文滚动。执行 `/compact` 的进度、结果和持久化另行处理。 |
| `/pwd`（`/cwd`）、无参数 `/remote`、`/ps`、`/advisor-stats` | 分别显示主工作目录与附加根、当前服务端点、后台终端及其命令与最近输出、Advisor 统计。`AdvisorStats` 当前被格式化成通用 `AdvisorMessage`；保留结构化统计至 UI，将统计与咨询回执分流。`/remote URL` 和 `/remote local` 继续执行切换。 |
| `/skills verbose`、`/mcp verbose`、`/keymap debug` | 技能清单与诊断、服务器/工具与诊断、键位诊断分别进报告。普通 `/skills`、`/mcp`、`/keymap` 继续打开对应管理页面。MCP 登录 URL 和成功/失败进当前登录页，关闭后可从对应命令重新打开，沿用现有授权与脱敏边界。 |
| `/subagents`、`/warnings`、`/goal`、`/approve`、`/worktree` | `/subagents` 当前先写状态再开 picker。合成一处列表/详情，保留选择切换与实时刷新。`/warnings` 统一空页和有警告的列表，保留复制、忽略。`/goal` 的无目标说明、`/approve` 无可批准项、`/worktree` 空列表在各自页面显示；编辑、批准及删除仍经过原交互。 |
| `/maintenance`、`/diff` | 前者当前从设置进入，释放 TUI 后直接打印服务器报告并等 Enter；后者已经是独立 diff overlay。把维护输出/退出码接入报告，保留更新通知与既有动作；diff 共用面板外框、页脚及输入，复用专用着色和长行浏览。 |
| `/review`、`/advisor-manual`、`/advisor`、`/advisor-off`、`/compact`、`/init` | 命令发起的咨询提示、状态/错误、review 结果这类命令呈现接入报告或当前操作页，review 应可看完整发现和位置。模型实际生成的消息、审查工作记录、压缩事件及 `/init` 提交的提示继续按会话契约入历史，避免在聊天中再插入一份命令报告。关闭面板不取消任务。 |
| `/model`、`/effort`、`/providers`、`/mode`、`/role`、`/permissions`、`/setup-default-sandbox`、`/cd`、`/rename`、`/fork`、`/new`、`/archive`、`/delete`、`/stop`（`/clean`） | 保留选择器、表单、确认及执行逻辑。模型/角色变更、权限授予、路径变更、终端停止数等目前由命令回调或 chatwidget 写入聊天的结果统一交给报告组件；已有页面显示结果区，无页面时由单页报告承接。错误和参数用法也走该命令的结果入口。 |
| `/export`、`/copy`、`/resume`、`/raw`、`/theme`、`/statusline`、`/title`、`/tui`、`/config`、`/presets`、`/advisor-settings`（`/advisor-models`）、`/hooks`、`/plugins`、`/memories` | 保留文件导出、剪贴板、恢复、设置和管理视图。覆盖导出路径、没有可复制答案、复制失败、保存结果、设置被更高层覆盖、格式错误和异步失败出口。活动页内反馈复用结果呈现；编辑时保留草稿和焦点。启动时的 hook 告警、插件生命周期告警仍归全局告警，能在 `/warnings` 查阅。 |
| `/agents`、`/tasks`、`/sidebar`、`/side`（`/btw`）、`/close`、`/mention`、`/clear`、`/exit`（`/quit`） | 本身是打开中心、切换视图、提交侧对话、插入字符、清屏或退出。沿用动作，只有产生面向用户的结果/错误时才接结果入口。保留侧会话自己的命令白名单。 |

验收以“打开查询前后会话和 UI 历史条数一致”覆盖纯查询；对有副作用的命令另断言服务端结果、真实会话事件和反馈各出现一次。扫描 `add_to_history`、`InsertHistoryCell`、`TurnUpdate::Notice/Error`、`add_info` 及 stdout 输出的调用方，逐个对照命令来源。不能把共享的 `Notice` 全局改成弹窗，否则后台唤醒、流式回答及启动警告也会抢焦点。[状态数据](../crates/tui/src/agent_bridge/commands.rs) · [上下文行生成](../crates/tui/src/history_cell/context.rs) · [远程端点查询](../crates/tui/src/agent_bridge/remote_session.rs) · [维护输出](../crates/tui/src/app/maintenance.rs) · [设置反馈](../crates/tui/src/app/preferences.rs)

## 通用报告组件

建议在 TUI 内新增 `ReportView`，由命令提供标题、带稳定 ID 的页签、段落/字段或专用正文及操作。普通报表使用现有 Ratatui 富文本行，字段另带可复制的原值；diff、摘要复用其已有渲染器。先实现 `/status` 和 `/context` 两个真实调用方再定公共 API。单页省去标签条；表单、授权确认和任务操作沿用原组件。

1. 在 dispatch 时打开 loading 页，沿现有 bridge / app-server 读取。用发起视图实例与端点、会话身份关联回包；更新时保留所选页和字段。关闭/替换报告、换端点、主/子对话切换时，迟到回包不能重开旧报告或改写另一个视图。加载、空结果、错误和重试都在面板内呈现。
2. 标题、填充式标签、可滚正文、固定页脚分别分配矩形。记录**本帧实际绘制**的 tab、正文行、上下翻页区和页脚动作的命中区。点击标签直接选中目标；Tab/Shift-Tab、左右键切分类；上下键选字段，PgUp/PgDn 或在正文滚动滚轮按可见页翻阅，Home/End 到边界。换页和 resize 后按字段 ID/可见区钳制偏移，页签较多时保持当前项可见。窄屏先压缩页脚措辞，再保留分页/关闭提示，极矮屏避免高度下溢。
3. 复用 `BottomPaneView::pointer_key`、命令视图包装、list keymap 与现有键位提示；若鼠标点第 N 页不能用现有单一 KeyCode 表示，为视图添加带坐标的已消费事件，并让包装器透传。所有操作由键盘/鼠标走同一选择方法。按键提示读取当前绑定，能复制时才显示复制。Esc 关闭最上层；审批和提问优先，报告关闭恢复原焦点。
4. 全屏及原生 scrollback 都通过应用持有的视图显示。scrollback 只在视图活动时接管所需鼠标，关闭时恢复原 `tui.scrollbackMouse`、滚动及选择行为；尊重 `alternateScreen` 设置。导出会话时不包含 UI 报告；复制报告只复制用户所选内容。页面从远端获取数据，键鼠、绘制和剪贴板在客户端处理。

## 左侧 Command Center

复用 `AgentsCenter` 作为唯一的列表/选择模型，保留现有 All、Needs you、Working、Ready、Inactive、Archived 六个过滤项、按项目/目录/状态/模型分组、搜索、固定/隐藏、子会话、归档/恢复、新会话及工作树动作。数据继续走 `center_reader` 和原服务操作。Codex 中依赖其云端或其他产品能力的行，由本项目已有能力生成；不展示无法执行的操作。[中心代码](../crates/tui/src/agents_center/mod.rs) · [后台读取](../crates/tui/src/agent_bridge/center_reads.rs) · [当前键位](../crates/tui/src/keymap/catalogue.rs)

| 可用空间与输入 | 实施规则 |
| --- | --- |
| 全屏宽屏 | 先从外框分配左栏和分隔，再将剩余区域交给现有聊天/右侧文件、侧对话、子 Agent 布局。采用上游 36+2+48 的双区起点；右栏是否并排按剩余区原有 100 列规则计算。两栏开启且空间不足时优先显示当前聚焦内容，不修改用户的打开意图；宽度恢复时自动复位。 |
| 窄屏 / 原生 scrollback | 窄屏中左栏聚焦时占满可用内容区，切回聊天即可继续输入，重新聚焦保留过滤、选中及滚动。原生 scrollback 采用临时整屏中心；若终端禁止切换缓冲区，就复用受管临时视图。退出后恢复原会话，不试图在终端已打印的历史旁留出固定列。 |
| 打开、关闭、拖动 | 左栏有独立的 `PaneMotion` 实例和可选用户宽度，状态保留到关闭动画最后一帧。反向切换从实际绘制宽度起步，resize 中重算目标；停稳后不再请求动画帧。复用右栏帧调度和直接到达目标宽度的无动画路径；窄屏用同一动画进度裁剪进入与退出的中心。保留 `/agents`、空输入框的左方向键与可重绑的 `global.open_agents`，增加可点击的左侧开关；分隔可拖动，命中区域随动画移动。 |
| 焦点、鼠标和并发 | 焦点在左栏、聊天、右栏、模态之间显式切换。滚轮按指针所在地路由，点击聊天后仍可编辑草稿。打开列表不夺取另一个会话控制权；用户确认切换后才走原流程。刷新按端点与 session ID 稳定选择，旧 /agents 的忙碌限制、待审批标记、未读状态及后续翻页保留。 |

中心内部按列表实际宽度重新排版。参照上游，留出右侧内边距后达到 57 列时，标题、状态和更新时间各占一列；更窄时标题单列，状态与分支等上下文移至第二行。若高度仅够两三行，滚轮按完整条目分页。键盘选中、鼠标点击、整行高亮共用同一份本帧行布局，拖动分隔后仍指向同一会话。验收覆盖列表净宽 56/57/58 列，以及从侧栏切到窄屏全宽的往返。

## 两种工具折叠

**设置归属。** 拟注册 `tui.groupToolCalls = false` 与 `tui.collapseTurnDetails = true`，分别代表“工作中按类别显示单行”和“最终回答时收起本回合工具”。在 `crates/config/src/tui.rs` 的设置描述、分层解码及必要的写出路径，和 `settings-types` 的有效偏好、默认值及所用 patch 路径同步接入。两项是即时生效的 Boolean，使用既有设置注册表、`/config`、`/tui`、CLI 及远端设置读写；客户端从服务端返回的有效偏好重建当前视图。旧配置缺项采用上述默认值，显式 false 可保存和清除，高层覆盖的提示遵循现有机制。手动展开属于当前会话的阅读状态，无须每次点击写配置。[注册与分层读取](../crates/config/src/tui.rs) · [类型和默认值](../crates/settings-types/src/terminal.rs) · [设置中心](../crates/tui/src/settings_center/registry.rs)

| 工作中单行 | 最终收起 | 行为 |
| --- | --- | --- |
| 关 | 关 | 当前版本基线，包括已有 Exploration 组、补丁三行预览和 Show detail。 |
| 开 | 关 | 仅相邻同类压成一行，完成后保持这种分类视图。 |
| 关 | 开（默认组合） | 工作期间外观与现状一致，最终回答上方出现可展开的回合工具摘要。 |
| 开 | 开 | 工作期间按类分组，最终统一收起；打开回合后还原工作中的分类行，可再展开每组。 |

**工具分类。** 以一次实际工具调用（会话、回合、call ID）计数；同一调用的流式输出、进度、完成回执更新原成员。使用已注册的工具身份与服务端 presenter 的 `AgentToolDisplay`，遵循命名空间与 `flattened_alias` 契约。一个可用的输出类型能细化展示，但通用 `Text/Fields/Content` 无法证明工具只读。接入点为现有 `ToolCallCell`、实时 `chatwidget/turn.rs` 与 `chatwidget/replay.rs`，抽出共用的分组判定。保留原始顺序、调用标签、错误和用户输入。[现有分类](../crates/tui/src/history_cell/tool/group.rs) · [呈现类型](../crates/contracts/src/tools/display.rs) · [文件工具](../crates/plugin-workspace-fs/src/presenter.rs) · [执行工具](../crates/plugin-execution/src/presenter.rs)

| 本项目类别 | 启用工作中单行后的策略 |
| --- | --- |
| 文件探索 | `read_file`、`list_directory`、`search_text` 按探索块合并，单行保留读取/列举/搜索计数和代表路径；`view_image` 单独归图片组。实际上传图片、用户消息和助手消息是边界。 |
| 命令与终端 | 连续模型 `exec_command` 显示“运行 N 条命令”，带运行/失败数；`write_stdin`、`resize_execution` 依已有执行身份显示为终端交互，保留每个调用的正文。用户主动输入的 `!command` 单独保留，不能吞掉用户输入或从脚本文字猜测其权限。 |
| 网络与发现 | 已有 web 搜索族及页面获取可分别汇总；工具发现、Skills 列表/读取、MCP 资源枚举/读取、记忆列表/查询/读取、会话或上下文只读查询按各自类别。相邻同一已知只读 MCP 工具可合并；运行时仅能识别 `mcp__` 前缀、未知外部插件及 `remote_agent` 时默认逐条展示。 |
| 文件变更 | `apply_patch`、`move_path`、`delete_path` 以及返回 Patch/Mutation 的插件优先保持独立。流式 patch 和最终结果共用原条目，保留三行改动预览及完整 diff。工作中相邻两次编辑仍可分辨。 |
| 有状态或待人处理 | `update_plan`、创建/更新 goal、写入记忆、启停 Skill、工作树状态变更、子 Agent 的派发/控制、向用户提问或需要审批的动作保持各自可操作的行。未知工具以原 presenter/通用输出独立显示；失败在摘要上保留数量和明确标记，可直接定位详情。 |

**回合折叠与可逆性。** 将分组行和回合摘要实现为显示投影，使原始成员仍可用于回放、搜索、复制、导出及 Show detail。新分组不能跨端点、会话、回合、用户输入、消息、审批或独立编辑行。历史翻页只在能证明两端成员真实相邻时合并；已分页的旧块、正在流式更新的尾部和重连补读按稳定 ID 去重。使用现有 disclosure 的鼠标按下/释放、`global.focus_activity`（默认 F4） 和 Enter/左右键，给回合摘要与类别行分别保存展开状态。手动打开后收到新帧、迟到结果或调整宽度，不得立即自动关回去。[实时事件映射](../crates/tui/src/agent_bridge/events.rs) · [会话事件](../crates/session-types/src/model/event.rs) · [回放](../crates/tui/src/chatwidget/replay.rs) · [点击与键盘展开](../crates/tui/src/transcript_view/disclosure.rs)

- 转发 `AssistantMessageStarted/Completed` 的阶段和 message ID，关联同回合的工具开始/结束。出现明确 `FinalAnswer` 且相关工具已结束、没有待答交互时，在最终正文开始呈现时自动合拢；阶段只在消息结束时补齐的 Provider 就在确认后合拢。未上报阶段时，等成功的 `TurnCompleted.final_answer_message_id` 与实际回答吻合再折；无工具则不生成空摘要。不能用输出静默时长、普通文本增量或“最近没有工具”猜测总结。
- 执行中、等待批准、后台终端还在产生属于当前工作的输出、取消或失败的回合须如实呈现；已脱离本回合且由任务中心跟踪的长驻进程不阻塞其他回合。若模型在最终阶段后又开始工具，恢复对应活动段，不能藏住新审批或错误。结束摘要收起**所有已完成的工具输出**，包括编辑，摘要标出编辑数、失败数，展开后编辑恢复独立预览；最终回答保持可读。
- 全屏聊天可以重排；原生终端已经滚过去的行无法可靠重写。scrollback 在仍可控的尾部使用同样规则，已打印部分保留，可从受管 transcript/pager 打开同一可折叠视图。原始视图、查找和导出均能访问全部已有内容。展开命令显示完整脚本与已接收输出；后端确实截断时保留标记，不做二次裁剪或伪造缺失字节。

## 新配色与表面迁移

将 `style.rs` 作为语义样式入口，集中定义主文本、次级文本、强调、选中填充/前景、焦点与未读、分隔、成功/注意/失败、用户输入块、计划块和浮层底色。沿用 Codex 对亮/暗背景的不同选择，真彩使用上游色，256 色使用现有近似映射，16 色或背景未知时使用可读的终端默认色、反显和粗体。若接入 OSC 10/11，放在 TUI 本地终端初始化并缓存，经过既有输入分流；不支持、无应答和 SSH/tmux 下直接使用回退，绘制和连接服务均无需等待查询。错误、选中和未读除颜色外还应有标签、字形或反显。[本地配色能力](../crates/tui/src/terminal_palette.rs) · [共享样式](../crates/tui/src/style.rs) · [Codex picker](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/bottom_pane/picker_style.rs)

按表面迁移：聊天消息、composer、working、状态行与侧栏；Command Center 和报告；`/tasks`、`/resume`、设置中心、选择器、表单、确认、审批和用户提问；最后是 pager、diff、工具详情、主题预览。复用 `section_tab_style`，统一当前分类填充。对显式状态行配色、语法主题、diff 增删及命令输出自带 SGR 分别保留语义，选中这些内容时仍须可读。按真实终端能力做快照，避免在各 widget 内复制 RGB 常量。移植源码按仓库现有做法记录上游提交和许可。

## 实施顺序与验收

| 提交阶段 | 完成条件 |
| --- | --- |
| 1. 固定行为基线并抽公共报告 | 复用现有 `/tasks`、`/resume` 标签样式，落地 `/status`、`/context`。真实键盘、标签及页脚点击、滚轮、整页翻阅、中文宽字符、窄屏和 resize 可用；后退还原草稿/焦点，查询不添历史。 |
| 2. 收敛命令输出 | 按 60 项清单及别名逐个核对同步、异步、空、失败、参数与成功分支。覆盖 `/subagents` 刷新/选择、`/warnings` 复制/忽略、MCP 登录、维护退出码和 review 结果。两条查询反序返回、关闭后回包、同 ID 不同服务器均不串页；真实会话数据和授权动作有独立断言。 |
| 3. 左侧中心与自适应布局 | 接入独立运动状态、焦点和命中区域，先测试纯布局，再做真实交互。覆盖 85/86/87 列、左栏分配后余宽 99/100 列、两侧同时打开、拖动、动画中反向、调整窗口、窄屏往返及 scrollback 还原。保持原中心所有操作，侧栏失焦时主会话照常流式更新。 |
| 4. 两个注册表字段与工作中分组 | 验证两项默认值、旧配置缺项、上下层覆盖、清除、`/config` 与 CLI 写入、远程重连和热应用。四种开关组合分别验收。用真实 presenter 及 live/replay 断言连续读、混合读/搜、命令完整输出、双编辑、交互、未知插件、失败及分页边界。 |
| 5. 总结阶段自动收起 | 覆盖显式最终阶段、无 phase 回退、工具后有中间文本再调用、并行/迟到结果、后台任务、待答、失败/取消、无工具、重连与分页。收起/展开前后比较源数据、复制、搜索和导出；回合、分类与单工具三层各自可操作。 |
| 6. 正式风格与联调 | 更新上述全部表面并审查快照。以浅/深背景、真彩/256/16 色、未知能力、长文本和宽字符验收；检查鼠标不穿透弹层，禁用鼠标时可用键盘完成相同行为。用隔离目录的 TUI 与真实远程服务验证设置只写服务器、会话切换和断线恢复。 |
| 7. 复核与文档 | 对照命令注册表、工具呈现类型、旧显示快照及四种开关组合复审。更新双语 terminal-interface、configuration/config-reference 与涉及的快捷键/配置生成源。完成后移除临时计划。 |

阶段测试优先运行对应 TUI、config 和 settings-types 套件及受影响的真实服务/PTY 用例，新增断言针对实际渲染与命中区域。收尾按仓库规则运行 `cargo fmt --all --check`、带 `-D warnings` 的全工作区 check、clippy、`cargo xtask check` 和全工作区 all-features 测试；正式站点同步变更时运行 Bun 的格式、类型、测试和预渲染检查。验收分别记录 Linux、Windows、macOS 和远程 PTY 的结果。

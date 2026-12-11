# TUI 报告、侧栏与对话显示对齐计划

分析基线为 hanafubuki-agent `769ce6cce2a2` 和本地 `../codex` 的 `e03a04055117`。本文记录源码分析、拟实施的改动和验收条件。本次交付到计划为止。

## 1. 报告底部使用统一快捷键提示

`/status` 和 `/context` 共用 `ReportView`。当前渲染把键位和说明拼成字符串，动态键位还经由 `Span::from(key).content` 丢掉了样式，最后整段 `.dim()`。标签页本身已经使用选中样式。文件预览、侧栏等处已经有共用实现，键帽加粗且显式移除 DIM，说明文字单独着色。`HintLine::new` 还能给出实际绘制项目的列范围。[报告组件](../crates/tui/src/report_view.rs) · [键位样式](../crates/tui/src/key_hint.rs) · [页脚与点击范围](../crates/tui/src/footer_hint.rs)

把每项组织为键位、说明和现有的 `Control`，使用 `shortcut` 和单行 `HintLine` 绘制，再将可见项的范围映射到同一个操作。翻页采用实际 keymap，未绑定的键不占位。切页、横移、复制仍按当前页能力出现。窄宽度优先保留关闭键，末尾省略的项目和分隔符没有点击动作。

**验收**　在真实报告的测试缓冲区分别断言键位和说明的样式。在多页、单页、横向溢出、自定义翻页键和窄屏条件下核对点击位置，确认滚轮、键盘翻页、复制与 Esc 仍可用。[现有报告测试](../crates/tui/src/report_view/tests.rs)

## 2. 按命令实际产生结果的步骤路由

历史提交 `89926415` 的父版本在 `ModelChanged` 中执行 `add_to_history`。当前相同分支先更新模型、会话头和状态栏，最后执行 `show_result("model", …)`。`ChatWidget` 和 `CommandContext` 的通用结果路径都能发出 `AppEvent::CommandReport`，应用随后打开一个报告。选择器即使已经关闭，确认消息仍能重新盖住输入框。查询另有 `query_report`、`read_report` 和带请求 ID 的回复路径。[命令上下文](../crates/tui/src/commands/mod.rs) · [模型及其他命令的回执](../crates/tui/src/chatwidget/commands.rs) · [应用事件分发](../crates/tui/src/app/mod.rs) · [查询请求绑定](../crates/tui/src/agent_bridge/commands.rs)

| 用户操作 | 目标位置 | 实施要点 |
| --- | --- | --- |
| 直接要求展示信息，如 `/status`、`/context`、`/pwd`、`/ps`、`/diff`、`/skills verbose`、`/mcp verbose`、压缩报告 | 底部报告 | 保留标签、等待态、查询错误、请求 ID 和关闭后丢弃迟到回复的行为。直接在客户端算出的报告也显式走报告入口。 |
| 打开 `/model` 并选择，或从 `/effort`、`/role`、`/mode` 的选择器确认 | 发起操作的对话 | 复用现有信息历史单元。闲置与运行中的模型、推理强度回执保留原文，包括下次模型请求才生效的说明。取消选择不产生成功回执。 |
| 选择后执行，例如 `/stop` 确认、`/review` 选择目标并运行、从目录或工作树界面确认操作 | 发起操作的对话 | 完成、取消运行或执行失败按原有语义进入对话。保留彩色评审结果等原内容。提交前的输入错误或选项加载提示仍由原界面显示。 |
| 管理界面继续编辑，例如设置中心保存后仍停在原页、模型列表继续加载、MCP 登录需要下一步 | 当前交互界面 | 保留有后续动作的表单、列表、登录和错误反馈；已经结束且原本向对话报告结果的路径接入对话。 |

实施时在产生结果的位置明确调用报告或已有的历史插入入口。对同一命令的直接参数、打开选择器、最终回执分别判断；若同一异步回复由两条路径共用，沿发起请求传递展示目的。不要用“回复到达时是否恰好有弹窗”判断。逐处审核 `show_result`、直接发送的 `CommandReport` 和 `ReadReport`，覆盖 `/presets`、`/goal`、`/export`、`/subagents`、`/advisor`、`/recap` 及侧会话分发。利用既有历史事件到达正确会话，不把 UI 确认消息写入模型上下文。[确认与终端回执](../crates/tui/src/commands/terminals.rs) · [评审流程](../crates/tui/src/commands/review/mod.rs) · [侧会话事件路由](../crates/tui/src/app/workspace/routing.rs)

**验收**　从斜杠入口选择新模型，确认选择器关闭、输入框可继续编辑、模型标题刷新，历史只新增一条回执。覆盖运行中选择、取消、侧会话和延迟回复。对照 `/status` 与 `/ps` 分别验证结构化查询与普通异步查询，关闭报告再打开另一个报告，旧回复不得覆盖新页。验证 `/stop` 与 `/review` 的选择后结果。

## 3. 窄屏右侧栏的打开与关闭动画

左右栏已共用 `PaneMotion`，曲线为 smoothstep，时长 180 ms，帧间隔 16 ms，反向切换从上次绘制的进度出发。左侧 `CenterDock::layout` 在小于 86 列时让获得焦点的面板以可用全宽为目标，再乘动画进度。右侧有三个限制：`advance_pane_motion` 仅在宽度至少 100 列时动画，`split_panes_at` 在窄屏直接返回空，`capture_closing_sidebar` 仅抓取有 divider 的布局。单独放宽动画条件看不到完整的退出动画。[左栏布局](../crates/tui/src/app/workspace/center_dock.rs) · [动画时钟](../crates/tui/src/app/workspace/pane_motion.rs) · [右栏布局](../crates/tui/src/app/workspace/panes/mod.rs) · [关闭时取帧](../crates/tui/src/app/workspace/sidebar/visibility.rs)

- 在左栏布局分配后的会话区域内计算右栏。达到现有分栏宽度时沿用用户宽度和分隔条；窄屏按实际展示的面板或获得焦点的侧会话，以可用全宽为目标，从右边缘滑入。主会话获得焦点时，即使另一会话仍存在，也要能退出窄屏侧栏。
- 由同一帧布局给出主区、实际可见右区、标签条、恢复按钮与点击范围。窄屏关闭时按实际右区抓取最后画面，复用关闭快照绘制到进度归零。使用已有调度和书写缓冲区，保留快速反转、宽屏拖拽、显式放大和 Scrollback 临时进入全屏的生命周期。[逐帧绘制](../crates/tui/src/app/owned.rs) · [快照裁剪](../crates/tui/src/app/workspace/panes/snapshot.rs)
- 用可控时间验证打开和关闭的起点、中间列宽、终点和反转。测 80、99、100 列、动画中 resize、左右栏同时使用，以及 chooser、文件页和第二对话。按键与右上角按钮均可操作；关闭后草稿、所选 tab、焦点和鼠标区域正确，不留残影。

## 4. 最终答复折叠整个工作过程

现有 `TurnTools::active` 要求 `calls != 0`，工具单元持有该回合状态。中途的助手 Markdown 和思考单元独立进入历史，所以即使工具已经收起，中途发现仍然可见。另一个 `TurnCompletionSummary` 在回答之后画一条横线，耗时来自当时的状态控件。远程回放又有一次信息损失：服务端已能用最终消息 ID 产生 `FinalAnswer` 标记，但展示协议把助手消息简化为 `Assistant(String)`，推理项也没有回合键。仅改一行标题无法让实时、重连、分页恢复一致。[实时事件](../crates/tui/src/chatwidget/turn.rs) · [折叠状态](../crates/tui/src/history_cell/turn_tools.rs) · [旧计时行](../crates/tui/src/history_cell/mod.rs) · [服务端投影](../crates/agent/src/service/presentation.rs) · [回放](../crates/tui/src/chatwidget/replay.rs)

Codex 全屏视图按原始顺序保留单元，用完成标记、消息阶段和所属回合关联工作过程，将折叠控件挂在用户提示之后，最终回答单独可读。它保留完整记录供查找和详情使用，缺乏时间时有按条目数的回退。上游完成标签格式化工作时长与本地日期；本项目另有思考耗时，需按需求插入中间。[Codex 回合归属](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/transcript_view/turn_details.rs) · [Codex 耗时和日期](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/history_cell/separators.rs)

1. **保留归属和阶段。** 使用 `(source_session_id, turn_id)` 和助手消息 ID，给助手文本、思考和工具投影传递回合归属。实时桥接保留已有的可选 `Commentary` / `FinalAnswer` 阶段；回放保留最终消息 ID，远程展示 ID 重映射同步覆盖新条目。流式提交的每段文本沿用同一消息身份。用户输入、插话、审批交互和最终答案/最终计划保持可见。[展示协议](../crates/client-types/src/transcript.rs) · [事件映射](../crates/tui/src/agent_bridge/events.rs) · [远程映射](../crates/tui/src/agent_bridge/backend/presentation.rs)
2. **沿用可靠的触发点。** 有明确最终阶段且当前回合的工具及阻塞问题已结束时，可在最终答复流出时收起。无阶段时等待服务端成功完成并指明最终消息，届时才能区分前文与答案。等待模型、工具一时为空均不足以触发。继续调用工具、失败、中断沿用重新打开逻辑。只有中途发现而没有工具也可折叠；纯最终回答没有空控件。原始内容保留，展开按时间顺序还原。
3. **统一计时来源。** 内核在 `settle_turn_working_time` 把 `turn_working_millis` 写在本回合最后的持久项，最终消息标记可能在另一项。沿用这次原子提交，将回合终止时刻和已观察到的累计思考时长作为可选展示数据传出，并在历史中保留恢复所需的缺项。思考使用回合级累计计时，避免重叠推理项重复求和。实时与回放按回合键汇合这些数据，包括两项分属不同页的情况。最终答复正在流出时先显示已有字段，终止事件到达后更新原行；完成时间取服务器记录，在客户端转成本地时间。旧会话缺哪个字段就省哪个，全无计时时用条目数，避免显示恢复当天的时间。[计时落盘](../crates/kernel/src/service/persistence.rs) · [历史字段](../crates/session-types/src/conversation.rs) · [推理累计](../crates/session-types/src/model/reasoning.rs)
4. **合并显示与交互。** 在工作过程原来的位置、最终答案之前保留一条摘要，两列起始缩进，窄屏按可用宽度退让。控件随视图展开状态显示 `▸` 或 `▾`。回合摘要接管计时时消除答案后的重复横线；关闭自动折叠时仍能看到既有的完整过程。点击摘要或用现有 F4 聚焦、Enter 切换，只影响该视图与该回合。展开、重新折叠、收到最终计时均保持滚动锚点。原始文本、查找、复制、导出均能访问完整内容；呈现用的箭头和状态标签不混入模型历史。原生 Scrollback 只更新受管尾部，已写入终端的较早内容继续由 Ctrl-T 的保留视图访问。[折叠交互](../crates/tui/src/transcript_view/disclosure.rs) · [Scrollback](../crates/tui/src/app/scrollback.rs)

以下为次日查看 12 月 10 日回合的验收文本，行首含缩进。耗时使用小时、分钟、秒；今天只显示时刻，跨年补年份，使用本地 24 小时制。正的亚秒耗时显示 `<1s`，没有观测到思考时省去整段。

```text
  ▸ Worked for 2h 19m 5s • Dec 10 at 22:49
  ▸ Worked for 2h 19m 5s • Thought for 5s • Dec 10 at 22:49
  ▾ Worked for 2h 19m 5s • Thought for 5s • Dec 10 at 22:49
```

## 5. 同类工具分组的摘要行

`tui.groupToolCalls` 默认关闭，开启后使用 `compact_category`；探索文件、执行命令等在各自类别内相邻合并，补丁、提问、用户 shell 等仍有各自的显示边界。当前摘要从第一列开始，使用圆点和粗体标题。`ActivityDisclosure::Header` 把首行注册为点击目标，却没有随展开状态切换箭头。Codex 用灰暗的普通字重、向右/向下的箭头和缩进；普通活动缩进为 `min(width / 4, 4)`，回合控件上游在 prompt 下另行定位。本项目回合行按用户要求显式留出左边距。终端参考实现通过 DIM、字重与留白形成“小字”的视觉层级，字符仍占标准终端网格。[分组与摘要](../crates/tui/src/history_cell/tool/group.rs) · [本项目布局](../crates/tui/src/transcript_view/layout.rs) · [Codex 控件布局](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/transcript_view/text.rs)

与回合摘要共用带展开状态的标题绘制和命中计算。用低强调灰色绘制说明文字，用可辨别的文字标出运行中和失败数量。缩进、箭头、标签只绘制一次；组展开后标题保留，下方照原顺序展示完整命令、输出和文件路径。保留编辑预览、详情展开、迟到输出与正在运行的单元。工具组设置关闭时仍走当前展示；`tui.collapseTurnDetails` 独立控制最终回合折叠，默认开启。测试两个开关的四种组合，包含回合展开后再次展开内部组、偏好热更新和回放。[工具单元](../crates/tui/src/history_cell/tool/mod.rs) · [既有设置](../crates/config/src/tui.rs)

## 6. 对话、文件预览和底部状态栏配色

| 表面 | 当前实现与参考 | 计划 |
| --- | --- | --- |
| 对话 Markdown | 本项目行内代码写死 `.cyan()`；Codex 从当前语法主题的 `markup.inline.raw.string.markdown`、`markup.raw.inline.markdown` 等 scope 选色，标题、强调和链接各有语义。 | 移植按主题取色的 Markdown 样式，默认主题下行内代码呈柔和绿色。正文仍可读，链接保留下划线，粗体和标题保留层次。流式、最终文本、预览渲染、历史重绘使用同一组样式。 |
| 文件预览与代码块 | 文件预览已有共享语法高亮器；本项目缺省为 `ansi`，Codex 亮背景用 Catppuccin Latte，深色或未知背景用 Mocha，两款均已内置。 | 复用本项目终端色深和背景提示，统一未指定主题时的选择。联动启动、偏好热更新、选择器预览与取消还原。已选 `ansi`、其他内置主题及服务端提供的自定义主题继续优先。复查预览缓存及历史重绘，切主题后立即生效。 |
| 底部状态栏 | `session-title` 当前走 heading scope 与 Magenta 回退；实际显示随终端和主题而变。Codex 对有 thread ID 的标题使用线程颜色，并非所有标题固定橙色。 | 按本次目标让缺省会话标题显示浅橙/桃色，浅背景选有对比度的同色系。单项 `statusLinePalette` 覆盖仍优先，关闭状态栏彩色时按原有弱化显示；模型、目录、用量、告警各保留自己的语义色。 |

在同一对话中用普通文本、行内代码、标题、链接、围栏代码和文件预览作并排验收。验证深浅背景、真彩与 ANSI 降级、显式主题、自定义标题色和关闭状态栏彩色。检查文件选中行、搜索命中、diff 增删行、工具原始 ANSI 输出仍能辨识。[本项目 Markdown](../crates/tui/src/markdown_render/mod.rs) · [文件预览](../crates/tui/src/sidebar_files/document.rs) · [语法主题](../crates/tui/src/render/highlight/themes.rs) · [终端能力](../crates/tui/src/terminal_palette.rs) · [状态栏优先级](../crates/tui/src/appearance/mod.rs) · [Codex Markdown](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/markdown_render.rs) · [Codex 默认主题](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/render/highlight.rs) · [Codex 状态栏](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/bottom_pane/status_line_style.rs)

## 提交顺序和最终验证

| 顺序 | 可独立审核的提交 | 验收重点 |
| --- | --- | --- |
| 1 | 报告页脚复用共用组件 | 键帽样式、改键、鼠标范围与窄屏。 |
| 2 | 分开直接查询和选择后回执 | 逐个核销命令调用点；本地启动与连接现有服务器均从真实命令入口验证。 |
| 3 | 右栏窄屏双向动画 | 固定时钟的帧几何、关闭快照和输入路由，加终端实际开关与 resize。 |
| 4 | 补齐实时与分页投影的回合身份、时间 | 用有阶段、无阶段、重叠思考、跨页和缺字段的历史测试服务端与远程回放。若涉及生成的协议或 SDK，按仓库流程重新生成并验证。 |
| 5 | 展示完整回合折叠和共享的灰色箭头标题 | 分别覆盖有工具、仅中途发现、仅最终答复、计划、异步等待、取消、失败、续跑；固定时钟逐字核对上述三行，检查点击、F4/Enter 和 Ctrl-T。 |
| 6 | 工具分组接入相同标题 | 验证两个设置的四种组合、读取/执行/编辑混排、详情内容和历史顺序。 |
| 7 | 默认配色、预览和状态栏 | 测实际单元格颜色与修饰符；终端人工核对深浅主题、摘要和标题的层级。纯文本快照无法检验颜色。 |
| 8 | 正式文档和收尾 | 中英文终端说明更新命令结果、动画和两层折叠；配置说明更新默认外观及既有设置描述，同步需要生成的参考。逐项复核本表和实际代码，通过验证后移除临时计划。 |

实现期间先跑相关 crate 的定向测试；收尾运行 `cargo fmt --all --check`、`RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`cargo xtask check` 和 `cargo test --workspace --all-features`。正式站点修改后运行仓库规定的 Bun 格式、检查、测试与带部署前缀的构建，并检查预渲染页面。人工验证记录终端型号、宽度、配色和显示模式，分别标注实测平台。当前文档阶段只核对差异和源码引用。[构建与测试](../site/content/docs/building-testing.en.mdx) · [终端界面](../site/content/docs/terminal-interface.en.mdx) · [设置参考](../site/content/docs/config-reference.en.mdx)

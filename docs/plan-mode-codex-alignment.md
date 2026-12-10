# Plan 模式对齐 Codex 的分析与实施计划

状态为待实施。对照本仓库 `4b14791d` 和相邻 Codex `e03a04055117b7b24c7a49e1007b9172b5e6c54f`。本文以这两个提交的源码、现有测试和已提交的模型请求快照为依据。下文标为拟议的接口和行为均属于后续实施阶段。

## 目标与可观测结果

Plan 是一次协作约定。模型先探索事实，通过提问确定影响方案的选择，再交付可以实施的计划。切入 Plan 后，模型应能用当前环境原本提供的命令、文件、MCP、插件和子 Agent 工具调查问题，例如执行 `git diff`，或运行只产生构建缓存的定向测试。计划提示要求模型避免修改受版本控制的文件、改配置、执行部署等实施动作。用户在 Plan 中说“开始实现”仍是规划该工作；显式切换模式或接受计划后才开始实施。

在同一模型、权限、角色、功能和插件配置下，两种模式应提供相同的常规工具目录与发现能力。启用的 `update_plan` 在 Plan 中仍可被模型识别；实际调用收到解释“这是执行阶段的进度清单”的工具错误。用户需要强制限制写入时，由现有沙箱、权限和角色策略提供相应保证。Plan 提示本身不具备这种强制性。这个行为变化需要在切换界面和正式文档中明示。

## 源码对照

| 路径 | 相邻 Codex | 本项目及影响 |
| --- | --- | --- |
| 工具发现与调用 | `add_core_utility_tools` 依据 `update_plan_enabled` 注册 `PlanHandler`。`handle_call` 对函数调用先检查当前模式，再解析清单参数；在 Plan 下直接返回给模型，因而不会发出 `PlanUpdate`。命令、补丁和 MCP 走各自的能力、权限与执行路径。 [注册](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/core/src/tools/spec_plan.rs#L1506) · [调用](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/core/src/tools/handlers/plan.rs#L63) | `AgentToolPlanner` 合并所有 contributor 之后、构建搜索索引之前，按 `ToolEffect::ReadOnly` 过滤注册和动态来源；内置工具另走 `allowed_in_mode`，仅留下提问与压缩工具。即使调用已解析到 handler，执行管道仍会再拒绝一次；内置分支则在解析参数后给通用错误。 [目录](../crates/kernel/src/tool_catalog/contributor.rs) · [内置判定](../crates/kernel/src/core_tools/mod.rs) · [插件执行](../crates/kernel/src/service/tool_execution/handler.rs) · [内置执行](../crates/kernel/src/service/tool_execution/fixed.rs) |
| 命令与带副作用的工具 | Plan 模板区分探索和实施。静态分析、dry run、测试、写入非跟踪构建产物可以用于验证方案；修改源文件、写回式格式化和执行迁移属于实施。TUI 的 `!` 单独提交用户命令，核心有独立入口。 [模式模板](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/collaboration-mode-templates/templates/plan.md) · [用户输入](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/chatwidget/input_submission.rs) · [核心入口](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/core/src/session/handlers.rs) | `exec_command` 被整个移除，`git status` 也无法由模型执行。用户输入的 `!` 还有两个独立的拒绝点，分别在空闲回合准入及已有回合中附加命令时。Skills 的管理分支还有自有 Plan 检查。MCP 缺少只读提示或标记为破坏性的工具会被分类为写操作，随全局过滤消失。 [回合准入](../crates/kernel/src/service/turn/state.rs) · [回合内命令](../crates/kernel/src/service/tool_execution/user_shell.rs) · [Skills](../crates/agent/src/plugins/skills/mod.rs) · [MCP 分类](../crates/plugin-mcp/src/tool.rs) |
| 模式提示与澄清 | 预设提供协作指令，Plan 内置推理强度为 Medium，支持 Plan 专用推理设置。服务端可以按模式、模型与指令内容更新上下文。提问受功能、可用模式和根线程资格约束，Plan 中的标准提问阻塞等待回答。 [预设](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/models-manager/src/collaboration_mode_presets.rs) · [模式上下文](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/core/src/context/world_state/collaboration_mode.rs) · [提问](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/core/src/tools/handlers/request_user_input.rs) | 已有三阶段模板、阻塞提问及单独的异步提问。核心把模式文本拼进模型 instructions，现文案明确要求只使用只读工具。只放开执行路径会留下相互矛盾的模型指令。 [模板](../crates/kernel/src/prompts/plan.md) · [采样](../crates/kernel/src/service/sampling/mod.rs) · [基础提示](../crates/agent/src/prompts/base.md) |
| 提案与实施交接 | 流解析器分离普通文本和 `<proposed_plan>`；TUI 在 Plan 回合看到计划项后检查队列、弹层和其他提示，再提供同会话实施、清上下文后实施、留在 Plan 三项。清上下文选项新建线程。 [解析](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/utils/stream-parser/src/proposed_plan.rs) · [弹出时机](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/chatwidget/turn_runtime.rs#L268) · [选项](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/chatwidget/plan_implementation.rs) · [新线程](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/app/session_lifecycle.rs#L1656) | 已有流式计划事件、持久化、历史重放、导出和 `exec` 输出。已有同会话实施的 facade 方法和精确准入，TUI 与远程协议还没接上，用户目前需手动切模式再发消息。 [投影](../crates/kernel/src/service/plan_output.rs) · [facade](../crates/agent/src/service/turns.rs) · [现行使用说明](../site/content/docs/plan-mode.en.mdx) |
| 自动工作 | Codex 区分用户、恢复与自动启动。自动回合检查当前和拟用的模式；Goal 扩展单独对待 Plan 的活动与记账。 [准入](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/core/src/session/turn_input.rs#L82) · [Goal](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/ext/goal/src/extension.rs) | Goal 已经在 Plan 中停止自动 continuation；`TurnAdmission::Wake` 走另一条路径。开放 `spawn_agent` 后，子任务完成和后台通知更容易经过这里。应区分交付探索结果、自动发起新工作、用户同意实施三者。 [Goal](../crates/agent/src/plugins/goal/runtime.rs) · [wake 服务](../crates/agent/src/service/background.rs) · [准入](../crates/kernel/src/service/turn/state.rs) |

**快照复核。** 两个 golden 使用同一 `first_request_with` 搭建场景。按请求 `tools[]` 的 `name`（缺失时取 `type`）比较，Default 有 43 项，Plan 有 26 项。差出的 17 项是 `apply_patch`、`create_goal`、`delete_path`、`exec_command`、`followup_task`、`interrupt_agent`、`list_tools`、`move_path`、`new_context`、`resize_execution`、`search_tools`、`send_message`、`spawn_agent`、`update_goal`、`update_plan`、`write_stdin` 和原生 `tool_search`。还少了 `subagent_guidance` 和后台终端上下文。这是该请求夹具的线级差集；动态 MCP 目录、没有启用的工具、尚未发现的 handler 另行测试。搜索项消失也可能来自过滤后缺少 deferred 工具，不能简单把 17 项逐个加入白名单。[生成用例](../crates/agent/src/tests/golden.rs) · [Default 请求](../crates/agent/src/tests/golden/default_mode_request.json) · [Plan 请求](../crates/agent/src/tests/golden/plan_mode_request.json)

## 对齐时保留的本地契约

- **权限按实际调用判定。** 保留 scope、插件启停与 lease、Provider 能力、direct/deferred 暴露、参数规范化、并发类别、沙箱、审批与结果提交。MCP 的 `readOnlyHint` 仍参与原有分类；未标注的工具无需重新标成只读才能被探索。模型调用 `exec_command` 与用户键入 `!` 的来源由内核确定，二者各走现有授权分支。宿主插件仍可获取真实的 `ToolCallContext.mode` 并执行其明确声明的产品规则。[工具契约](../crates/contracts/src/tools/handler.rs) · [插件规则](../site/content/docs/plugin-rules.en.mdx) · [用户命令入口](../crates/agent/src/service/turns.rs)
- **角色策略有独立来源。** Claude agent 导入器把 `permissionMode: plan` 映射为 Manual 上限、15 个工具名及条件性的 `mcp__*` 拒绝。它创建的是外部角色 scope；会话的 `AgentSessionMode::Plan` 是另一字段。保留导入结果和用户显式 `tools` / `disallowedTools`，将常量与测试命名改为 Claude 角色语义，移除“导入名单必须等于会话模式差集”的断言；若涉及公开导出，同步当前调用方和文档。受限角色切换 Default 也不能解除角色限制。[导入](../crates/packages/src/claude_agents.rs) · [角色集成用例](../crates/agent/src/tests/packages/roles.rs)
- **规划子任务沿用父级约束。** 本项目新建子会话会复制父配置并收窄 scope。用真实 `spawn_agent` 覆盖空历史和继承历史两条路径，子任务仍收到 Plan 指令、角色约束和原有深度限制。已有的独立审查流程保留其只读工作区契约。[子会话](../crates/kernel/src/service/session/child.rs) · [子 Agent 调度](../crates/agent/src/plugins/subagents/service/mod.rs) · [审查用例](../crates/agent/src/plugins/review/tests.rs)
- **服务端拥有状态。** `/mode`、Shift+Tab 和远程 `session/set-mode` 已有正常入口。切换受 generation、revision、运行回合和压缩状态保护。保留服务端为唯一状态源，TUI 不自行改变权限或沙箱；恢复、嵌入和远程连接使用相同的模式。[切换](../crates/kernel/src/service/session/skills.rs) · [协议处理](../crates/app-server/src/dispatch/session_settings.rs) · [TUI](../crates/tui/src/commands/mode.rs)

## 分阶段实施与验收

每阶段单独提交，阶段 1 和 2 连续交付。所有路径都从正常注册、模型请求、服务端准入或 UI 输入进入测试。

### 1. 对齐工具目录和执行边界

1. 删除目录和 handler 执行中的通用 Plan/`ToolEffect` 否决；移除 `AgentCoreTool::allowed_in_mode` 作为目录白名单的用途。继续按实际配置决定 `new_context`、压缩工具、异步提问、工具搜索和扩展的暴露；保留 scope、模型输入能力和按调用绑定身份的校验。
2. 在内置 `UpdatePlan` 的调度分支单独判定 Plan，位置在已确认调用身份之后、解析清单参数和提交清单之前。返回可供模型纠正的工具结果，说明应使用正式提案；正常记录本次调用及失败回执。不得写任务清单、发 `TaskPlanUpdated`、触发批准或中断整个回合。Default 的清单成功路径不变。
3. 去掉 Skills 的重复模式拒绝，保留启停 Skill 的授权与信任检查。解除空闲 `!` 及活动回合中 `!` 的两处 Plan 拒绝，复用 `ToolCallOrigin`、工作目录、沙箱及原有审批规则。不按命令字符串猜测是否“只读”。同步修正 `ToolEffect`、MCP、子 Agent 以及导入角色中描述旧行为的注释。
4. 固定比较条件后，验证注册工具、动态工具、未知注解 MCP、原生/兼容搜索、命名空间重名工具的发现与调用；用真实 `exec_command` 执行 `git status`、读取子进程输出。模拟模型主动要求写入时，在只读沙箱或需批准的配置下仍观察到对应拒绝或审批。再用受控临时工作区证明允许的调用到达 handler。覆盖 `update_plan` 正常/错误参数、Default 可用、Plan 调用后模型仍能给出提案；分别测试闲置和活动回合中的用户命令。[注册工具用例](../crates/kernel/tests/loop_contract/handlers.rs) · [动态工具用例](../crates/kernel/tests/loop_contract/sources.rs) · [MCP 用例](../crates/agent/src/tests/pipeline.rs) · [用户命令用例](../crates/agent/src/tests/user_shell.rs)

### 2. 让模型得到一致的规划指令

以现有 `plan.md` 为单一模式模板，补上 Codex 对探索、验证、实施的例子；要求先调查可查事实，对影响设计的偏好再用 `request_user_input`。保留三阶段、用户措辞不能切模式、单个正式 `<proposed_plan>`、修订时完整替换。根据该步骤真实能力生成或选择适当措辞，避免在受限角色、无交互或无命令环境中承诺工具可用。`request_user_input` 保持等待，已有异步工具仍依其功能和资格运行，不将异步回答的到达视为实施授权。

检查基础提示、动态 `subagent_guidance`、后台终端说明及工具描述，避免同时告诉模型“可以调查”和“只能使用只读工具”。沿用现有 instructions、缓存前缀和 Provider 适配，切出 Plan 后下一次请求应只带有效的 Default 指令；无需另造一套 Codex 世界状态协议。用 `HANAFUBUKI_AGENT_UPDATE_GOLDEN=1` 定向重生成受影响的请求 golden，审阅工具项、上下文和角色过滤的实际差异。现有跨 Provider 计划投影测试继续断言文本和事件；模型措辞质量另用同一任务在两个模式下交互检查，不把模型一定会挑某条命令写成测试。[基础上下文](../crates/kernel/src/service/sampling/prompt.rs) · [子 Agent 指引](../crates/agent/src/plugins/subagents/prompt.rs) · [跨协议验收](../crates/kernel/tests/loop_contract/user_input.rs)

### 3. 处理自动回合与待回答交互

核对 Goal 的 admitted、记账与 continuation，以及 wake 的来源、入队、准入、确认消费。采用 Codex 的用户/自动启动区别：Plan 期间为现有探索任务交付工具结果、子 Agent 完成通知和用户回答；后台事件单独抵达空闲 Plan 会话时保留待处理状态，等用户继续或离开 Plan 后再按已有规则消费。恢复已有回合不能丢失工具结果、批准、问题或重复扣减预算。Goal 无人值守续跑不得把完成的提案变成实施回合。测试覆盖 Plan 中有活跃 Goal、等待子 Agent、断线重连、切回 Default，以及已有活动回合收到后台结果。直接检查队列状态与模型请求次数，防止仅挡住启动却不断重试。[wake 准入](../crates/kernel/src/service/wake/admission.rs) · [回合状态](../crates/kernel/src/service/turn/state.rs) · [Goal 记账](../crates/agent/src/plugins/goal/runtime.rs)

### 4. 接通服务端的计划实施操作

- **同会话实施。** 增加拟议的 `session/implement-plan` 请求，复用 facade 的 `submit_plan_implementation_with_sink` 和既有 turn 接受结果、事件流与远程控制权检查。引用服务端的 session、generation、revision、最终 message ID；本地桥和远程客户端均调用对应服务操作。内核已能原子切回 Default 并启动回合，应直接复用。比对最终提交的非空计划；陈旧选择、忙碌、被替换的回答或无有效计划返回已有类型化错误。不要先调 `set-mode` 再拼一条聊天消息。[请求类型](../crates/session-types/src/model/session.rs) · [准入测试](../crates/kernel/tests/loop_contract/user_input.rs) · [协议入口](../crates/app-server-protocol/src/method.rs)
- **新会话实施。** 在相同逻辑操作中区分当前/新会话目标；向服务端提交源计划引用，由服务端读取已批准文本，用正常会话创建入口在同一服务端创建独立 Default 会话并提交该计划。沿用有效工作区、Provider/模型、角色、权限和沙箱，重新建立新会话的普通上下文；只带计划和实施请求，源会话保留 Plan、历史及草稿。返回可供附着的目标会话和 turn。创建后若回合准入失败，向客户端返回已创建的会话身份和错误，使用户能恢复；UI 双击或重连不能隐式再次创建并提交。
- **传输与回放。** `AgentTranscriptEntry::Plan` 当前只给重放端计划文本，实时桥也把部分标识投影成简单的 PlanDelta/PlanCompleted。传递或通过现有会话查询取得精确的可实施计划引用；服务端验证最终消息与会话状态，客户端不以屏幕末尾的文字充当引用。远程方法沿用严格 IPC 输入、既有事件游标、owner 和订阅机制；新增协议字段同步类型、SDK 和相关协议文档。嵌入端可直接使用同一服务。验收覆盖当前/新会话、拒绝、断线、重复提交、源历史导出以及两客户端看到同一结果。[回放投影](../crates/agent/src/service/presentation.rs) · [实时桥](../crates/tui/src/agent_bridge/events.rs) · [远程客户端](../crates/app-server-client/src/service/session.rs)

### 5. TUI 提案交接与推理强度

增加 Codex 已有的 `/plan [任务]` 快捷入口，与现有 `/mode` 和 Shift+Tab 共用服务端模式切换。无参数只进入 Plan；带参数时先确认服务端已在 Plan，再通过普通用户输入路径提交正文、附件和提及。已经在 Plan 时不会切回 Default。切换失败、模型不可用或附件不受支持时保留草稿；运行中沿用本项目的切换准入，不能把参数抢先作为 Default 任务发出。本地和远端分别验证裸命令、带参、已在 Plan、忙碌与切换失败。[Codex 分派](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/chatwidget/slash_dispatch.rs#L1047) · [本项目命令入口](../crates/tui/src/commands/mod.rs)

在成功回合结束、最终消息有合格提案、无待答审批/提问和排队的用户输入时，使用现有选择器给出“在此会话实施”“新会话中仅带计划实施”“留在 Plan”。选中前不改变模式。展示当前上下文占用以帮助决定是否新开会话；Esc 保留草稿、焦点及计划。恢复历史允许用户主动对仍有效的提案操作；单纯浏览、切换焦点和事件重放不自动再次弹窗。流式正文、计划块、`exec` 文本/JSON、导出继续复用现有投影。测试标签被拆成多个增量、标签外说明文字、修订、多个或未闭合块、纯问题回合和同一事件重放，只有当前已提交的合格提案可实施。[计划投影](../crates/kernel/src/service/plan_output.rs) · [TUI 回放](../crates/tui/src/chatwidget/replay.rs) · [CLI 输出](../crates/cli/src/exec/output.rs)

借鉴 Codex 的 Plan 专用推理偏好，通过现有模型设置注册表增加可清除的可选 Plan reasoning effort，并接入 `/effort` 和远程设置。拟议优先级为显式 Plan 偏好、模型支持的 Plan 预设 Medium、当前模型的既有有效策略；模型不支持该档或不支持推理参数时使用既有能力解析。已有明确的模型或角色限制优先。只为本次请求计算有效值，切回 Default 恢复原 effort；切模型、resume 与新会话实施均以目标模型重新计算。覆盖旧配置缺项、覆盖与清除、服务器持久化、远程重连及 Default 值不被改写。[Codex 设置处理](https://github.com/openai/codex/blob/e03a04055117b7b24c7a49e1007b9172b5e6c54f/codex-rs/tui/src/chatwidget/settings.rs#L212) · [本项目模型设置](../crates/app-server/src/dispatch/session_settings.rs) · [配置参考](../site/content/docs/config-reference.en.mdx)

### 6. 集成验收与正式文档

| 场景 | 通过条件 |
| --- | --- |
| 嵌入、独立服务、远程 TUI | 同一配置观察到一致的工具目录、调用错误、审批和计划结果。远程客户端使用隔离的数据目录；命令执行、设置写入、新会话创建都发生在服务器。 |
| Default → Plan → Default、恢复与模型切换 | 每个请求只收到当前模式的指令、工具与有效 effort；权限、沙箱、角色名单、工作区和旧提案均可按契约读取。旧会话无需重写历史。 |
| 工具发现与错误 | 直接、deferred、原生/兼容搜索及 MCP 动态工具均能按原能力到达；`update_plan` 的 Plan 失败清晰可恢复。多插件同名情况下拒绝只作用于内核的清单工具。 |
| 人在回路 | 规划阶段的阻塞问题能回答、取消、重连；合法测试可以执行，越权动作仍由策略处理。一个计划只启动用户选中的一次实施，拒绝实施后可以继续修订。 |
| 历史与显示 | 现有 Plan 块、工作清单和普通 Markdown 各按类型显示；服务器、TUI 和 SDK 对同会话/新会话的结果一致。普通 `exec` 和没有交互 UI 的宿主可输出计划且不会自动实施。 |

分阶段运行改动所属的 kernel、agent、TUI、app-server 及其 client 集成测试，再运行 `cargo fmt --all --check`、`RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features`、`cargo clippy --workspace --all-targets --all-features -- -D warnings`、`cargo xtask check` 和 `cargo test --workspace --all-features`。协议或 SDK 改动须跑现有跨进程/SDK 测试。最后同步中英文 Plan mode、Terminal interface、Architecture、Plugin rules、Internals、Embedding、MCP、远程协议及配置参考，以仓库站点检查验证两种语言。复查残留的旧声明、旧模式过滤和 golden 后移除此临时计划。[现行 Plan 文档](../site/content/docs/plan-mode.mdx) · [仓库验收规则](../site/content/docs/building-testing.en.mdx)

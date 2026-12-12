# 会话轨迹与上下文分析插件移植计划

本文是实施前的临时计划。分析基线为 hanafubuki-agent [`eb402863`](https://github.com/licyk/hanafubuki-agent/commit/eb402863db3e72374b858f4100ad46def762e6bc)（0.21.5）和 deepseek-harness [`bb6cdc3826`](https://github.com/deepseek-ai/deepseek-harness/commit/bb6cdc38265d7e445b9ae6e18ff025cc918a9b87)。下文把已核对的代码行为、建议采用的设计和待执行的验收分开。当前提交只增加本文。

## 1. 交付目标

保留 `/context` 快速查看当前请求。新增 `/trajectory` 打开独立的会话轨迹视图，回答三个问题。

1. 这次工作经历了哪些轮次、模型请求、工具执行和压缩？时间主要花在哪里？失败或重试发生在哪一步？
2. 哪一次请求的上下文增长最多？增长来自工具结果、用户输入、系统指令、工具目录、图片，还是其他上下文？模型实际报告的输入与本地估计差多少？
3. 为什么触发压缩？当时使用哪个模型、窗口和阈值？压缩结果是否真正采用？下一次请求实际占用了多少？

**一个新增 crate、两个 Kardia 注册入口、一个统一的 Trajectory 功能。** 只新增后端 `plugin-trajectory`，在持有会话的 Agent 实例中注册分析服务。终端入口放在现有 `tui` crate 的 `plugins::trajectory` 模块中，向每个终端的 UI 宿主注册命令和视图。用户通过一个插件总开关和一个 `/trajectory` 命令使用这项功能。

嵌入宿主可以直接查询，CLI 和远程 TUI 共用服务器上的数据。打开、滚动、搜索、关闭都不提交对话、不调用模型、不改变压缩决策。TUI 断开后工作和记录继续。

## 2. 参考实现中值得移植的部分

以下文件相对 deepseek-harness 的 [`packages/client/ui-trajectory/src/`](https://github.com/deepseek-ai/deepseek-harness/tree/bb6cdc38265d7e445b9ae6e18ff025cc918a9b87/packages/client/ui-trajectory/src)。对照其[中文说明](https://github.com/deepseek-ai/deepseek-harness/blob/bb6cdc38265d7e445b9ae6e18ff025cc918a9b87/packages/client/ui-trajectory/README.zh.md)和实际代码后，移植边界如下。

| 参考位置 | 实际职责 | 在本项目中的落点 |
| --- | --- | --- |
| `client/index.ts`、`client/trajectory-snapshot-builder.ts` | 注册会话视图，基于共享会话窗口独立组装记录，关联请求头、步骤、输出和中断 | 由服务端对已提交历史做只读投影。聊天折叠、滚动和消息过滤均不影响轨迹 |
| `client/trajectory-message-definitions.ts`、`client/trajectory-{assistant,tool,compaction}-definition.ts` | 区分注入来源、助手输出、重试、嵌套调用、压缩和轮次间事件 | 映射本项目的消息、工具、子会话、终端任务、窗口替换与分层压缩。只有明确父子引用才嵌套 |
| `client/trajectory-request-header-definition.ts` | 恢复请求使用的提示词与工具，合并同一步的相关变化 | 关联已有提示词快照，补记工具目录与指令的变化依据。缺少前序页时允许稍后补全 |
| `client/TrajectoryTable.tsx`、`client/trajectory-virtual-rows.ts`、`client/trajectory-search-index.ts` | 从尾部加载、窗口化、折叠、匹配隐藏行和定位 | 服务端游标分页，终端只排版可见区。搜索区分已加载范围与继续向前查找 |
| `client/timeline.ts`、`client/TrajectoryTimeline.tsx` | 输入、模型、工具三条时间线，可按顺序或耗时显示，选择范围、缩放、平移 | Ratatui 字符图与记录表联动。缺少计时时仍可按记录顺序导航 |
| `index.ts`、`client/watch-tool-result.ts` | Host 仅在当前 Session 实例存活时暂存工具原值，检查器按需订阅 | 项目已有规范工具结果、截断标记和服务端展示器。详情读取允许展示的结果，不另存未裁剪值或增加原始结果缓存 |

参考项目的[上下文仪表](https://github.com/deepseek-ai/deepseek-harness/blob/bb6cdc38265d7e445b9ae6e18ff025cc918a9b87/packages/client/ui-conversation/src/client/skeleton/ContextMeter.tsx)单独消费 `contextPressure` 和 `contextBreakdown`。本项目在轨迹中增加逐请求组成、相邻变化和压缩依据，复用现有 `/context` 算法。保留交互语义，用本项目的工具类型、终端主题、快捷键和协议实现。无需引入浏览器、React、Cordis 或独立 Web 服务。

## 3. 当前代码能提供什么

### 3.1 请求和统计

- [轮次循环](../crates/kernel/src/service/turn/loop_driver.rs)先准备步骤、检查压缩，再开始采样。[begin_sampling](../crates/kernel/src/service/sampling/request.rs)递增步骤、提交上下文变化并发出 `SamplingStarted`。一次步骤可以有多次尝试。图片、推理参数和流中断回退可以沿用步骤，工具编码回退重新规划并开启下一步。供应商拒绝过长输入后还可能压缩并重进循环。
- [run_sampling_request_once](../crates/kernel/src/service/sampling/stream/mod.rs)在 `model.stream` 前对实际组装的 `ModelRequest` 执行 [compose_request](../crates/kernel/src/service/sampling/composition.rs)。这时已经应用历史投影、图片处理、工具规划和当前尝试的回退。它是统一模型接口的请求，供应商适配器还会编码和重试，不能据此宣称精确记录了每次 HTTP 发送。
- [AgentSentRequest](../crates/session-types/src/model/context_composition.rs) 只有运行时最近一份，下一次捕获会覆盖。没有该值时 `session_context` 可能返回 `Next` 或 `Unavailable`。前者缺少真实采样步骤准备的插件内容。事后轮询 `/context` 会漏掉快速连续的请求，也会把预测误当成事实。
- [commit_sampling_response](../crates/kernel/src/service/sampling/commit.rs)收到单次用量并提交响应。[next_model_usage](../crates/kernel/src/service/sampling/mod.rs)还维护累计值与压缩校准基线。上一次有供应商基线、本次未报告用量时，它可能返回 `None`，运行时保留旧值。必须直接捕获本次的可选 `ModelUsage`。现有 [SamplingCommitted](../crates/contracts/src/observer/mod.rs) 在提交后发出，仅含会话、轮次、代次和记忆引用，无法单独提供逐次测量，也不能承担持久化工作。

### 3.2 历史与实测样本

[历史契约](../crates/session-types/src/conversation.rs)以版本 5 的 JSONL 增量记录为准。记录可含运行时检查点、条目追加、条目更新及模型上下文边界。[SQLite 投影](../crates/history/src/store/projection/materialize.rs)保存记录偏移、条目和轮次等索引。[普通历史](../crates/history/src/store/query/transcript.rs)按可见血缘读取，[当前模型上下文](../crates/history/src/store/query/context.rs)按压缩边界恢复。只读当前窗口会丢失压缩前的经过，只读聊天渲染结果会漏掉提示词、工具选择和没有可见回复的步骤。

用 `jq` 只读检查仓库 [golden 历史样本](../crates/agent/src/tests/golden)。5 个 JSONL 文件共 64 条记录，其中 37 条含运行时检查点，23 条含用量，没有检查点保存 `sentRequest`。这些是仓库固定样本，不代表用户日常会话的分布。复核命令可在仓库根目录执行。

```sh
find crates/agent/src/tests/golden -name '*.jsonl' -exec cat {} + |
  jq -s '[length, ([.[].payload.runtimeCheckpoint | objects] | length),
    ([.[].payload.runtimeCheckpoint.usage | objects] | length),
    ([.[].payload.runtimeCheckpoint | objects | select(has("sentRequest"))] | length)]'
```

[工具往返样本](../crates/agent/src/tests/golden/history/active/2026/11/05/session-2026-11-05T12-23-48-1.jsonl)可直接用作回归用例。

| 记录序号 | 检查点中的步骤 | 变化 | 最近输入 | 累计输入 | 轨迹应如何处理 |
| --- | ---: | --- | ---: | ---: | --- |
| 4 | 1 | 追加工具调用 | 9,011 | 9,011 | 第一次响应，仅有工具调用 |
| 7 | 1 | 追加工具结果 | 9,011 | 9,011 | 归入原调用 |
| 10 | 2 | 追加助手消息 | 9,066 | 18,077 | 第二次响应 |
| 11 | 2 | 更新同一消息快照 | 9,066 | 18,077 | 更新结束状态，不再增加请求 |

两次输入都标记为 `estimated`。第二次增长 55，当前请求 9,066，累计 18,077。不能把 55 全部归给某个工具，也不能把 18,077 当作上下文占用。样本的序号 4 和 5 还共用同一会话修订号 7，说明修订号本身不能当记录主键。

### 3.3 工具、压缩和客户端

- [工具调度](../crates/kernel/src/service/tool_execution/scheduler.rs)允许并行执行、按调用顺序提交。[工具完成](../crates/kernel/src/service/tool_execution/completion.rs)会规范化输出并保存后发出 `ToolCompleted`。执行结束、结果提交、后台进程退出是三个时点。仅比较两条历史记录的落盘时间会把等待前序工具提交的时间也算入执行耗时。
- [自动压缩判断](../crates/kernel/src/service/compaction/admission.rs)使用当时的模型窗口、输出预留、阈值、校准值或已有的供应商计数结果。[安装](../crates/kernel/src/service/compaction/commit.rs)会更新窗口及下一请求估计。[后台生成](../crates/kernel/src/service/compaction/background/launch.rs)完成就可能计入用量，[采用](../crates/kernel/src/service/compaction/background/adopt.rs)可以更晚发生。分层压缩的 `ContextCompressed` 由工具结果提交产生，另有 `ContextCompressionFailed`，并非每次都换窗口。
- [会话事件](../crates/session-types/src/model/event.rs)有序号、代次和截断指示，能驱动实时刷新。重启后不能依赖内存事件还在。[服务端历史展示](../crates/agent/src/service/presentation.rs)已处理跨页工具结果、旁路会话边界和思考回放过滤，这些规则需要共用。
- [插件命令](../crates/ui-host/src/command.rs)支持选择、内置命令、静态报告和调用服务端动作。[报告](../crates/extension-types/src/actions.rs)只有页面和文本行，[扩展动作](../crates/app-server/src/dispatch/authorization.rs)要求管理权限。[终端启动](../crates/tui/src/interface/startup.rs)的常规连接路径目前传空的额外插件列表。完整移植需要挂载原生界面插件、提供会话级只读查询和交互视图入口。

## 4. 代码布局与两个注册入口

代码按运行位置组织。下表中的目录是实施时的目标位置，新增的类型、方法、配置名和默认值在后续步骤中落实。

| 位置 | 构建与注册方式 | 职责 |
| --- | --- | --- |
| `crates/plugin-trajectory/` | 唯一新增的 crate，服务端通过 Agent 的 Kardia 宿主注册 `trajectory` | 提供只读服务，订阅测量，组装轨迹、查询和分析差异 |
| `crates/tui/src/plugins/trajectory/` | 现有 `hanafubuki-agent-tui` 内部模块，终端通过 `UiHost` 注册 `trajectory` | 打开视图，处理时间线、详情、搜索和键鼠交互 |
| `crates/session-types/src/trajectory/` | 现有 `session-types` 内部模块，无插件注册 | 分开定义历史测量和可传给客户端的结果类型，供两端复用 |

两个入口分属不同的 Kardia 宿主，各自管理生命周期。每个 Agent 实例只注册一次分析服务，每个终端只注册一次界面入口。服务器可以在没有终端的情况下运行，终端重连只切换数据来源。

```text
采样 / 工具执行 / 压缩 ── 可选测量 ──► 同一次历史提交 ──► JSONL + 已有偏移索引
                                                   │
会话运行时快照 + 可见历史记录 ◄────────────────────────┘
           │ 只读端口
           ▼
    plugin-trajectory ──► AgentApplicationService ──► 嵌入宿主
                                   │
                             app-server RPC
                                   │
                            TUI AgentBridge
                                   │
                          tui::plugins::trajectory
```

### 4.1 服务端入口与依赖方向

- 新增 `crates/plugin-trajectory`（`hanafubuki-agent-plugin-trajectory`）。在 [manifest](../crates/agent/src/host/manifest.rs) 挂载名为 `trajectory` 的 `Capability` 行，配同名描述符。模仿 [recap](../crates/agent/src/plugins/recap/mod.rs) 提供 `TrajectoryService`，由 [feature 调用](../crates/agent/src/service/features.rs)按次解析并隔离故障。插件负责分组、关联、差异与查询，不持有全局会话或第二份数据库。
- 由插件定义只读 `TrajectoryReadPort`，外观层参照 [AgentConversationReader](../crates/agent/src/conversation_reader.rs) 实现并由 `AgentPluginInputs` 注入。只提供当前可见范围内的记录页、条目详情及正在进行的状态，不授予启动会话、改设置、读任意文件或发模型请求的能力。历史读取放入 `BlockingService`，不在会话锁内做文件 I/O、排版或调用插件。
- 核心负责采集当场才知道的通用测量。由 `contracts` 定义只含数据的测量订阅注册项，在 [AgentKernelRegistries](../crates/kernel/src/plugin.rs) 暴露。插件启用记录时注册，退出随 Kardia effect 撤销。采样、工具及压缩在操作开始时检查有没有有效订阅，只采集一次。退出后不再为新操作采集，已开始的操作可随原提交收尾。无须在核心匹配插件名字、在每个 token 回调查询注册表或增加同步观察者写盘。
- 在 `session-types` 的轨迹模块里分别定义测量和报告类型。端口只返回筛选过的字段，禁止把整个检查点序列化给插件视图。`contracts` 不反向依赖 `session-types`。
- 在[工作区清单](../Cargo.toml)声明唯一新增的包和版本，由 [Agent](../crates/agent/Cargo.toml) 引用并挂载。[依赖检查](../xtask/src/dependencies.rs)只增补后端插件的合法依赖及外观层到该插件的依赖，保留 `client_boundary`。后端插件不能依赖 kernel、facade、history、其他插件或终端库。[TUI](../crates/tui/Cargo.toml) 复用已有的 `ui-host` 与 `session-types`，生产依赖树中不得出现后端插件。无需用 Cargo feature 在同一包里切换前后端。

### 4.2 统一的启用状态与设置

`/config plugins` 只列出一个 `trajectory`，以服务端插件状态为准。终端入口跟随当前连接的能力和可用状态，不新增独立的启用设置。`recordMeasurements` 只控制额外记录，隐藏命令只控制展示，两者都不改变插件总开关。

| 操作 | 服务端行为 | 终端行为 |
| --- | --- | --- |
| 正常启动 | 建议内置行默认开启，沿用 [Plugins 集合](../crates/agent/src/service/settings/plugins.rs) 和 `disabledPlugins` | 可用时展示 `/trajectory`，启动阶段不预取轨迹 |
| 只停止额外记录 | 建议 `pluginOptions.trajectory.recordMeasurements` 为布尔值，默认 `true`。关闭后停止新增测量，已有条目和原有会话历史照常可查 | 提示记录已关闭，区分未记录的区间 |
| 停用服务端插件或服务端以安全模式启动 | 服务和订阅不可用。拒绝新查询，既有历史不删除。重新启用从新开始的操作起生效 | 收到状态变化或查询不可用时退出视图、清理缓存，提示如何恢复，不取消正在运行的轮次 |
| 仅终端以安全模式启动 | 已连接的后台不受影响 | 只挂载内置核心行，不加载轨迹 UI 插件 |
| 只隐藏终端入口 | 服务与测量订阅不变 | 沿用 `tui.hiddenComponents`，按 `trajectory:open` 同时隐藏限定名和短名 |

在 [描述符与选项](../crates/agent/src/host/descriptors.rs)声明 `PluginOptionSchema`，经 [设置目录](../crates/agent/src/service/settings/mod.rs)进入 `/config pluginOptions.trajectory`、CLI `config get/set` 和嵌入设置接口，插件总开关继续走 `/config plugins`。默认值取同一来源，验证保存、清除覆盖、热更新、重启、远程设置、已恢复会话和子会话。记录属于实例诊断能力，和模型可用工具的角色过滤分开。只改本机界面不改变共享 daemon 的采集策略。

## 5. 记录与统计口径

### 5.1 各阶段保存的事实

| 时机 | 随操作保留的测量 | 对应提交 |
| --- | --- | --- |
| 采样准备与尝试开始 | 物理会话、轮次、代次、步骤、步骤内尝试序号，模型、路由标识、当时窗口 ID 和容量，开始时间、输入估计与组成 | 开始状态先供实时查询。以实际调用 `model.stream` 的尝试为单位，不能把预检、`Next` 或标题、回顾等会话外请求算作普通采样 |
| 收到有效输出和响应结束 | 首次、末次非空输出增量时间、完成耗时、输出估计、可选的本次报告、完成或不完整状态 | 在 [stream](../crates/kernel/src/service/sampling/stream/mod.rs) 收到响应结束事件时停止计时，随响应及对应条目提交。函数返回前还会运行工具，不能用整个函数耗时作为生成耗时 |
| 重试、取消、错误 | 尝试标识、阶段、重试原因类别、实际等待和结束状态，仅用安全错误分类 | 未成功尝试随下一次已有提交写入，最晚随轮次终止提交。重新开步保留前一次尝试的关联，不把工具失败回写为模型失败 |
| 工具启动、执行结束和结果提交 | 开始时间、单调时钟耗时、原调用引用、结果状态、截断信息。需要关联命令时使用已有的启动调用 ID | 在 `run_call` 返回前固定执行结束时间，经 `CompletedCall` 与输出一起提交。等待前序调用的时间独立显示。未执行、被拒绝、取消后补写的中断输出分别标注 |
| 压缩判断、生成、安装或弃用 | 压缩 ID、来源修订、触发原因、策略与阶段、决策输入及来源、阈值、前后窗口、耗时、压缩本身用量、采用结果 | 沿用压缩状态、后台用量和安装提交。成功生成与采用按同一操作关联。没有提交的后台失败只显示已知事实 |
| 分层压缩 | 关联 `compress` 调用、层级、块数、折叠量或失败回退 | 复用工具结果及已有压缩变化，不修改压缩链，也不把折叠量直接当作下一次请求减少量 |

时间线排序用历史顺序和操作关系，绝对时间只负责定位。耗时使用服务器单调时钟。参考 [ModelEvent](../crates/model-api/src/model/event.rs)，首个非空助手文本、可见思考或工具输入增量才是首个可观测输出。`ResponseStarted`、空增量和只有最终整块结果的事件不能给出首 token 时间。标明首输出延迟是客户端可观测近似值。步骤等待从首个尝试开始，包含退避，检查器另列每次尝试的时长。只有用量与生成区间都有依据时才计算速率。进程崩溃前尚未提交的细节允许缺失，恢复后按中断处理，绝不残留永久运行状态。

### 5.2 上下文与增量

1. **单次请求。** [ModelUsage](../crates/model-api/src/model/output.rs) 的 `input_tokens` 已包含缓存读取和写入。优先显示该次报告，缺失时显示该次估计并标明来源。缓存未报告显示“未报告”，显式零显示 0。窗口未知时隐藏百分比。会话累计、所选范围统计、当前占用分开显示，范围缺失时标记不完整。
2. **组成。** 直接复用 `AgentContextComposition` 的指令、工具定义、上下文片段、用户、助手、回传推理、工具调用及输出、续接、压缩摘要、图片和其他开销。总量按现有序列化与图片算法，不把分组舍入差强制分摊给工具。分项始终标为估算，禁止按供应商总量等比例伪造实测分项。
3. **增长来源。** 在现有序列化计数的遍历内捕获新加入、变化或移除的工具输入与结果，按调用标识记录字节变化。采用同一 `bytes_per_token`，按类别汇总后取整。对同一窗口的相邻请求，分别展示报告值之差和估计值之差、变化最大的类别及相关调用。跨页缺基线时按需读前一条请求，跨模型、校准口径或窗口变化时分段并显示原因。无法准确关联到单个工具时仅给出分组变化。
4. **提示词和工具目录。** 利用 [prompt](../crates/kernel/src/service/sampling/prompt.rs) 的顺序和 [ConversationItem](../crates/session-types/src/model/conversation_item.rs) 已保存的初始上下文、提示片段、世界状态、技能和延续信息。记录实际指令指纹与当次模型可见工具目录的变化，工具按精确命名空间及名称识别，用现有名称辅助函数展示。首个基线和变化时保留有序名称及规范指纹，重复步骤只引用基线。可显示已保存且获准展示的文本差异、工具增加、移除、定义变更和重排。只有指纹时显示“已变化，未保留正文”，不以当前设置重建旧请求。
5. **压缩解释。** 引用已有 [AgentContextTokenStatus](../crates/session-types/src/model/turn.rs) 与决策现场，分别标出预检估计、实际用来判断的计数及来源、当时有效阈值、触发路径、摘要请求用量、安装后下一请求估计和随后实发输入。区分手动、请求新窗口、阈值触发、供应商拒绝后重试和分层压缩退出。后台结果按生成时记用量，采用时只记一次窗口切换，过期、失败、取消不显示节省。不得为了看轨迹额外调用计数 API 或提交压缩。

### 5.3 原子提交与兼容读取

1. 在 `AgentConversationCommit`、`AgentConversationDelta` 和 `AgentHistoryRecordPayload` 上增加可缺省、空时省略的 `measurements` 集合。由 [构建提交](../crates/kernel/src/service/persistence.rs)和 [PendingHistoryCommit](../crates/history/src/store/mod.rs) 传递本次增量，不把整条轨迹加入每次运行时检查点、`ConversationItem` 或模型输入。没有额外测量时保持旧记录形态。成功应答才发布，失败和取消走原有[分阶段提交与回滚](../crates/kernel/src/service/durable.rs)，覆盖 drop guard 和延后终止的路径。写盘失败仍服从历史完整性契约。
2. 保持历史版本 5。依据 [JSONL 解码器](../crates/history/src/store/jsonl.rs)，直接提升版本会拒绝原有样本。新字段按来源容错，未知测量种类逐条跳过，可选字段异常单独留空，整组损坏只丢弃不可解码的测量，保留原文件。身份、血缘、核心历史损坏仍按原规则处理。附加数据异常不能阻断启动、投影重建、恢复、继续对话或创建分支。
3. [AgentHistoryStore](../crates/kernel/src/conversation/store.rs) 增加可选的记录分页读取能力。文件实现优先复用 [agent_history_records](../crates/history/src/store/projection/schema.rs) 的起止偏移，参照 [按偏移读取检查点](../crates/history/src/store/query/fork_checkpoint.rs)，在解析出的可见区间内读取一页。只在存储层解码和裁取所需字段。避免启动扫描、另建轨迹库、修改数据库版本和逐条从会话尾部搜工具。复用原有投影补齐与修复流程。[临时存储](../crates/kernel/src/conversation/ephemeral.rs)目前按 `model_context` 分页，新增测量只在内存中随可见记录保留和释放。自定义存储未实现时回退到 `list_items_page`，明确标注可用范围。
4. 页面以请求会话、`throughRevision` 和各可见段的记录截止位置固定范围，顺序使用血缘段、物理记录序号、记录内位置。沿用 [lineage](../crates/history/src/store/query/lineage.rs) 的父段排他截止与旁路会话的展示限制。游标绑定查询、方向和锚点，跨会话、超截止或失效的游标返回可识别错误。详情验证记录仍在同一可见范围。不能把客户端传来的父会话 ID 当作独立授权。
5. 条目用来源会话和 `item_id` 合并，`UpsertItemSnapshot` 更新原行。采样按来源会话、轮次、代次、步骤和尝试序号归组，工具按来源、轮次、步骤和 `call_id` 配对。用条目 ID 区分重名和重复调用。页边界缺少一端时显示待补全，必要时从锚点续读，不能凭位置猜测。单独 `/compact` 属于轮次间区域，旧数据沿用 [turn_completion](../crates/history/src/store/query/turn_completion.rs) 的归属修正。无模型调用的 `!command` 和取消轮次仍可见。
6. 对旧记录，先从新增的响应条目、同记录检查点的步骤、用量来源和相邻基线确认归属。工具调用独占的响应也算一步。没有新响应、仅更新快照、后台计费及不能排除沿用上次用量时，不把累计差或旧值填成本次用量。每个字段标明供应商报告、本地估算、历史可确认值或未记录。禁止静默补写旧历史。归档、恢复、删除、保留策略和分支依赖随原会话管理。

### 5.4 数据最小化

只追加时间、计数、关联键、变化指纹和必要的显示标识。正文从用户已有权查看的历史按需读取。保留输出截断、附件不可用、模型不透明压缩和工具缺少展示器等提示。详情、搜索、复制、诊断及协议都排除凭据、请求头、签名、审批敏感字段、内部推理回放、原始网络载荷和未授权附件。思考只显示当前历史界面允许的内容。图片按已有附件引用授权读取，列表仅含元数据。由服务端先裁取可展示内容，终端按现有规则净化控制字符。无需开启 `trace`，也不从日志提取轨迹。

## 6. 嵌入和远程接口

按 [会话功能分发](../crates/app-server/src/dispatch/queries.rs)、[协议方法](../crates/app-server-protocol/src/method.rs) 和 [TUI 后端](../crates/tui/src/agent_bridge/backend/mod.rs) 的路径接入。嵌入宿主直接调用同一 `AgentApplicationService` 方法。使用类型化参数与结果，TUI 不解析服务器文件、工具日志或报告文本。

| 拟议方法 | 输入 | 输出 |
| --- | --- | --- |
| `trajectory_page` / `session/trajectory-page` | 会话、方向、可选游标、页大小、可选搜索词和锚点 | 可见修订和边界、前后游标、分组行、当次测量、匹配位置、覆盖范围、记录开关、未完成操作摘要 |
| `trajectory_detail` / `session/trajectory-detail` | 同一会话、记录键、对应页面边界、详情分区和可选续读位置 | 选中项可展示的内容及元数据、已知前后变化、是否可续读、缺失原因 |

- 在 [初始化返回](../crates/app-server-protocol/src/payload.rs) 增加可缺省的轨迹协议支持标记，旧服务端缺字段即不可用。标记只说明协议支持，实际启用状态取自已有 [plugins/status](../crates/app-server/src/dispatch/manage.rs) 刷新和本次查询。服务器停用插件时返回可区分的 `FeatureUnavailable`，允许重新启用后再次进入。无需为检查入口而在冷启动阶段额外请求插件列表。
- 每次请求都经过 [known](../crates/app-server/src/dispatch/mod.rs) 确认当前连接持有目标会话，使用 `spawn_work` 异步处理。与 `history/presented-page` 同一权限边界。不能通过详情、搜索、父子跳转或附件绕开会话归属。设置修改继续要求管理权限。与 [Routes](../crates/app-server/src/routes.rs) 保持单一控制连接语义，多终端可各自查看所持会话，接管后旧连接不得再读。查询本身不执行 `resume` 或取得控制权。
- 请求遵守项目严格解码规则，登记 [strict-decoding-policy](../architecture/strict-decoding-policy.toml)。返回按数据来源容忍未知字段、未知行种类和缺失选填项。身份或锚点无效时拒绝对应查询。页面、详情和附件分开传输，长文本按 UTF-8 边界续读。沿用历史页大小约束，按实际编码字节适配传输，单一大项不能饿死其余行。区分分页未读完、生产端已截断、无权限、内容不可用。
- 视图打开时先接收当前会话已有事件，再拉尾页和在途摘要。把查询期间的变化合并后补读，避免订阅空隙。流式增量只更新可见的在途行。提交、工具状态、压缩和轮次终止合并触发增量刷新，不为每个 token 发 RPC。实时占位按步骤、尝试和调用身份与已提交行合并。事件截断、接管、重新连接或服务器实例变化时重取权威页面，不能按事件条数推断缺失记录。
- 请求附带后端、会话、视图实例和查询标识。关闭、换会话、切换 `/remote`、权限变化或插件卸载时取消待处理读取，丢弃旧回包，清除详情及搜索状态。取消只影响视图查询。任何故障只在本视图显示并允许重试，不能打断聊天、审批或后台任务。旧 TUI 不需要理解新事件，保留现有 `exec --json` 行为。

## 7. 终端交互

在现有 [TUI 模块树](../crates/tui/src/lib.rs) 增加 `plugins::trajectory`。终端入口调用 [ui_plugin](../crates/ui-host/src/command.rs)，传入所有者 `trajectory` 和本地命令名 `open`，由宿主限定为 `trajectory:open`。在[命令目录](../crates/tui/src/commands/directory.rs)为它提供默认短名 `/trajectory`，沿用别名冲突、隐藏、帮助、补全和快捷键规则。短名和限定名指向同一注册项，补全只展示一项。短名不得覆盖既有命令或用户别名。

在 `run_connecting` 和 [run_with_plugins](../crates/tui/src/interface/mod.rs) 共用的 [startup::run](../crates/tui/src/interface/startup.rs) 中，将轨迹入口与宿主提供的额外插件一起交给 [UiHost::start](../crates/ui-host/src/host.rs)。保持可选行身份，遵守终端安全模式。切换服务器时更新入口可用性并清理旧视图，不重复挂载。后端只通过第 6 节的会话接口提供数据，不再向命令目录发布同名服务器动作。

为 `Intent` 增加可信原生视图入口，沿用命令注册的所有者、存活检查和故障归属。TUI 在[覆盖层](../crates/tui/src/pager_overlay/mod.rs)中处理按键、鼠标、尺寸、主题与关闭。轨迹模块直接复用 TUI 组件，维护行、选择、时间轴、筛选与布局，由 `AgentBridge` 执行类型化请求。保留 [ReportView](../crates/tui/src/report_view.rs) 处理普通报告。远程包不能借此提供任意绘制代码。

### 7.1 页面结构

下图用第 3 节的历史样本演示宽屏布局，破折号表示当时未记录。上方概览与选中行联动，右侧在当前记录内切换详情。

```text
Trajectory    [轨迹]  上下文  压缩                     第 1 轮 · 2 次请求
顺序     输入 ▪        模型 ▰       工具 ▪       模型 ▰
────────────────────────────────────────────────────────────────────
▾ 第 1 轮                            │ 概览    输入    输出    变化
  ▾ 步骤 1   输入约 9,011            │ 步骤 2
    ▸ 工具调用与结果                  │ 输入估计     9,066   +55
  ▾ 步骤 2   输入约 9,066   +55      │ 供应商报告   —
    • 最终答复                        │ 会话累计    18,077
                                     │ 组成明细     未记录
 ↑↓ 选择   ←→ 折叠/展开   Enter 详情   / 搜索   ? 帮助   Esc 关闭
```

- **轨迹**按轮次、步骤、尝试排列，步骤内保留用户输入、中途引导、提示词变化、可见思考、助手消息、工具调用及结果、后台唤醒和压缩记录。可按轮次、调用和已知子调用折叠。未完成项、失败、取消、等待用户、重试和成功保留不同文字与符号。子 Agent 用已有关系显示入口，独立会话的消耗不并入父请求。
- **上下文**展示选中请求的模型、窗口、占用、输入输出和缓存，分组条形图与上一可比较请求对照，可从增量定位回关联记录。切换到提示词或工具目录差异时共用同一选择。列表头明确范围、估算和未记录的部分。
- **压缩**依次列出判断、开始、完成、采用或弃用。展示前后窗口、阈值来源、摘要和后续实际输入，可跳到压缩前后的请求。没有可读摘要的供应商结果只展示状态。
- **详情**按内容提供概览、输入、输出和变化。复用服务端 [工具展示器](../crates/kernel/src/service/tool_display.rs)及终端已有 Markdown、命令、补丁、语法高亮、换行和复制体验。单个详情才取完整可展示参数与结果，列表不展开所有大输出。工具结果已截断时保留说明，终端交互关联原进程，禁止重新执行。

### 7.2 交互与状态

- 从尾页打开，滚到顶部按需加载更早页面，前插页面保持选中行及相对位置。跟随尾部时显示新活动，用户上滚、搜索或选区后暂停，`End` 回到最新。只排版可见行，收起不丢选择，重新排版后按稳定键定位。聊天的 Group tool calls、Collapse tools at final answer、草稿和滚动位置完全独立。
- 拟用 `Tab` / `Shift+Tab` 切换页，方向键选择和折叠，`Enter` 打开详情，`PgUp` / `PgDn` 翻页，`/` 搜索，`n` / `N` 切换命中。搜索包含折叠行，可继续向更早历史查找，返回命中应展开祖先。切换查询取消旧搜索。未遍历全会话时不能显示“全会话无匹配”。
- 时间线可切换顺序、保留空闲间隔的真实时间和省略空闲的耗时视图。点击定位，悬停高亮显示时间，拖选区间，时间轴滚轮缩放，正文滚轮滚动。提供键盘选择区间、缩放、平移与重置。运行中的事件只标已知起点，真实时间缺失不能编造长度。窄屏改为列表与详情逐层切换，极窄时先隐藏次要列和图形。
- 页签、摘要和可折叠行都支持鼠标。底部使用统一 [footer_hint](../crates/tui/src/footer_hint.rs)、`key_hint` 与[快捷键帮助](../crates/tui/src/shortcut_help.rs)，展示实际绑定。帮助层优先捕获输入，`Esc` 逐层退出帮助、搜索、选区、详情、主视图，单次按键只处理一层。审批或提问到来时仍可及时处理，返回保留选择。全屏与滚屏模式都能退出并恢复草稿，不能把关窗键传给底层从而停止 Agent。

## 8. 实施顺序

每一步完成对应测试和审查后独立提交。新接口随第一个调用方接入，确保中间提交可构建。先跑通只读历史，再开启可选采集，最后接入界面。以下均为待办。

| 步骤 | 交付内容 | 该步通过条件 |
| --- | --- | --- |
| 1. 固定历史基线 | 在 [Agent 历史测试](../crates/agent/src/tests/golden.rs) 和 [存储分页测试](../crates/history/src/store/tests/paging.rs) 验证旧样本、更新记录、相同修订号、分支截止及工具跨页行为。记录启动、长会话读取和单步写入基线 | 以真实存储读样本得出第 3 节结果，保留原有 fixtures，不在测试中复制分组算法 |
| 2. 服务端只读插件 | 只新增 `plugin-trajectory` crate，在现有 `session-types` 定义共享结果。实现只读端口，通过服务端入口挂载描述符和服务，先从现有历史项归组。嵌入接口通过 feature 调用。更新工作区、锁文件、依赖检查及测试 | 既有历史可查询，聊天与模型请求不变。无 TUI 的嵌入宿主可以使用服务。禁用、安全模式、插件失败和重新启用都能独立验证 |
| 3. 历史记录分页 | 在历史存储中补齐按记录、修订和血缘分页，利用检查点恢复可信旧用量与压缩。补齐临时存储和宿主默认行为 | 工具独占步骤、空页、快照更新、多级 fork、旁路会话、失效游标、重建索引和归档恢复通过。单页请求无全库扫描 |
| 4. 可选采样测量 | 接入订阅注册项、`recordMeasurements` 和设置目录。接通开始、终止、流式首输出、本次报告与 JSONL 提交。更新所有提交构造方、读取器和测试夹具代码 | 设置生效和关闭均有测试。已有 [context 测试](../crates/agent/src/tests/context.rs)与轨迹同次请求一致，禁用时无额外字段，旧数据可续写 |
| 5. 重试与终止 | 关联回退尝试、过长拒绝、未完成输出、取消、流中断、drop 和崩溃恢复。处理失败回滚及内存占位替换 | 真实 [loop](../crates/kernel/tests/loop_contract/) 与 [persistence](../crates/kernel/tests/persistence_contract/) 契约测试覆盖成功、回退、提交失败和恢复。无重复记账、幽灵成功或永久运行行 |
| 6. 工具与提示词变化 | 补齐并行执行计时、截断标记、工具来源和结果贡献。按变化记录指令与目录依据。实现跨页差异、增量排行、工具展示及附件详情 | 覆盖命名空间、MCP、延迟工具、技能、角色切换、图片、计划模式、并行与长命令。大结果只在详情读取，无重复保存整段上下文 |
| 7. 压缩与窗口 | 接入 [压缩执行](../crates/kernel/src/service/compaction/execute.rs) 和第 5 节的决策、生成、安装、分层压缩事件。实现压缩前后查询 | [压缩测试](../crates/kernel/tests/compaction_contract/) 覆盖手动、自动、后台、拒绝重试、失败和分层回退。采用与生成分开，模型切换后按当时窗口显示 |
| 8. 协议与实时刷新 | 增加两个只读方法和初始化能力，完成服务端鉴权、后台查询、搜索续读、客户端封装、[远程 ID 映射](../crates/tui/src/agent_bridge/backend/remote/ids.rs)、取消与重连 | [同进程](../crates/app-server/tests/one_process.rs)、[套接字](../crates/app-server/tests/socket_transport.rs) 和 WebSocket 测试覆盖分页、旧端、跨会话拒绝、无管理权限、接管和重放。嵌入与远程结果语义一致 |
| 9. 注册终端入口 | 在 `tui` 内实现 `plugins::trajectory`，接入命令、默认别名、可信视图入口、加载、错误、轨迹表与详情。将 `crates/tui/src/plugins/` 纳入[插件 panic 检查](../xtask/src/plugin_panics.rs) | 两种启动路径各注册一次。验证别名冲突、隐藏、卸载、重连、旧后台和无会话提示。生产 TUI 依赖检查通过，无重复开关或命令 |
| 10. 完成交互 | 完成上下文与压缩页、三轨时间线、区间导航、折叠搜索、键鼠、统一提示、窄屏、跟随尾部及可见区排版 | 快照、事件分发与 PTY 用例覆盖第 7 节，检查悬停、帮助、焦点、切换和异步回包，无对话界面回归 |
| 11. 复核与收尾 | 逐项对照本文和参考实现，补齐缺项，再完成下节全量测试与实机验证。更新正式中英文文档 | 留下结果、平台、性能对照和未覆盖项，全部要求满足后移除本文并提交推送 |

## 9. 最终验收与交付

### 9.1 自动化与故障验证

| 场景 | 必须观察到的结果 |
| --- | --- |
| 构建和依赖边界 | 相对基线，工作区仅增加 `hanafubuki-agent-plugin-trajectory`。用 `cargo tree --locked -p <包名> --edges normal` 分别核对 `hanafubuki-agent-tui` 和 `hanafubuki-agent`。独立 TUI 不引入服务端插件或 kernel，嵌入库不引入 TUI、UI 宿主或 Ratatui。关闭 CLI 的 `tui` feature 后服务端仍可提供轨迹查询 |
| 两个入口与统一设置 | 默认配置下，两个终端连接同一 Agent 实例并各自持有会话。实例只有一份分析服务和一份测量订阅，每个终端只有一条轨迹命令。`/config plugins` 只有一个 `trajectory` 开关。停用后两端查询均不可用，重新启用后各自恢复。关闭一个终端不影响另一终端或后台记录 |
| 旧历史与新历史混合 | 复制全部仓库历史样本，使用真实历史存储打开、翻页、读详情、恢复并继续对话。第 3 节样本严格为两次请求。思考、目标、分支样本不丢项，不伪造分项或时间。新步骤有测量，原文件保持原样 |
| 计数准确性 | 用受控供应商应答覆盖输入 1,200、缓存读取 900，输入仍为 1,200。再返回无用量、零缓存、仅写缓存、连续相同用量。报告和估计不混用，累计与窗口独立，检查 [模型切换用例](../crates/agent/src/tests/context_usage.rs) 和上限拒绝后学习窗口 |
| 工具与长任务 | 两个并行调用按逆序完成、工具调用与结果分处两页、重复名字跨命名空间、执行失败、命令经多次 `write_stdin` 后退出。执行时长与提交顺序各自正确。折叠聊天后轨迹依旧完整。含图片和大输出的详情支持续读 |
| 压缩与恢复 | 覆盖 `/compact`、无轮次压缩、轮中压缩、本地摘要、Responses 两种压缩路径、后台结果采用和废弃、分层成功和失败。窗口只在实际安装后切换，跨窗口不做同口径增量。重启、重建索引与 fork 后仍能定位旧请求 |
| 持久化与权限 | 向副本注入未知测量、错误可选字段、部分尾行、写入失败、投影落后和不可见父段游标。可用会话仍能恢复，损坏处理遵守既有隔离规则。控制权移交后旧连接查询被拒。检查返回、搜索、复制和非 trace 日志不含隐藏内容 |
| 插件生命周期 | 运行中禁用、重启、重新启用、只停记录、进入安全模式、插件故障、关闭视图后收到旧回包。无残留注册或重复条目，外部来宾没有新增读取能力。确认模型请求、工具目录、压缩结果、审批和请求 golden 不受查看或开关影响 |

### 9.2 实机路径

1. 使用独立 `HANAFUBUKI_AGENT_HOME`、临时工作区和真实 CLI、daemon、TUI，沿用 [PTY 测试入口](../crates/cli/tests/update_prompt/main.rs) 驱动受控模型产生多步对话。用同一请求的 `/context`、模型应答、历史记录和 `/trajectory` 交叉核对。反复打开视图，模型请求数、对话条目和会话修订不应因查询增加。
2. 任务运行时打开轨迹，上滚、搜索折叠项、展开详情、缩放、切换宽窄屏。在帮助层按 `Esc`，仅帮助消失，再退出轨迹，任务继续。验证审批和提问可操作、主输入框草稿恢复、鼠标及纯键盘路径一致。全屏和滚屏各跑一遍。
3. 让长命令跨越客户端断开，后台继续执行。重连同一 daemon、重启 daemon 后分别恢复会话，核对最终状态、耗时、统计和详情。两个工作区连接同一 daemon，切换会话和移交控制权不串数据。通过认证 WebSocket 连接不同数据目录的服务端，验证本地没有远端历史也能浏览，远程设置只修改目标服务器。
4. 分别验证无终端的嵌入宿主直接查询、独立 TUI 连接远端、宿主通过 `run_with_plugins` 启动终端。验证非管理连接查看已持会话、旧 TUI 连接新后台和新 TUI 连接旧后台。缺能力时保留聊天与 `/context`。如有本机历史可用，在一致性副本上批量读取所有可用会话首页，抽取长对话、分支和压缩样本逐页核对。仅汇报数量、覆盖范围与失败类别，不提交私人会话或凭据。
5. 对比基线、插件关闭、开启但未打开视图和打开视图四种状态。用相同构建参数、会话规模、请求序列和终端尺寸记录冷启动到首个可编辑帧、首请求、每步提交耗时、每步新增字节、尾页及详情延迟、峰值内存和 RPC 数量。记录样本量和分位数。确认启动无轨迹扫描或额外往返，无逐 token 重读，首屏不读取整份历史，重复步骤不重复写入未变的工具定义及历史正文。发现开销异常先定位再复测，不为此增加整轮上限。

### 9.3 全量检查和正式文档

实施完成后按 [Rust CI](../.github/workflows/ci.yml) 和[站点工作流](../.github/workflows/site.yml) 准备相应平台依赖。在仓库根目录执行以下检查。当前只撰写计划，无需运行这些构建。

```sh
cargo fmt --all --check
RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo xtask check
cargo test --workspace --all-features --no-fail-fast

bun install --frozen-lockfile
bun run format:check:site
bun run site:check
bun run site:test
VITE_BASE_PATH=/hanafubuki-agent/ bun run site:build
```

- 逐项核对线上协议与嵌入接口、测试、界面快照和双语页面。正式说明同步到 `site/content/docs/` 中 [terminal-interface](../site/content/docs/terminal-interface.en.mdx)、[config-reference](../site/content/docs/config-reference.en.mdx)、[app-server](../site/content/docs/app-server.en.mdx)、[embedding](../site/content/docs/embedding.en.mdx)、[plugin-rules](../site/content/docs/plugin-rules.en.mdx)、[architecture](../site/content/docs/architecture.en.mdx) 和 [internals](../site/content/docs/internals.en.mdx) 的 `.mdx`、`.en.mdx` 两份文件。说明命令、默认值、采集内容、权限、停用、数据留存、统计口径和旧会话限制。
- 检查全部页面预渲染结果。对照计划逐项记录证据，复审遗漏并修复，按实际平台报告执行、跳过和阻塞情况。请求 golden 保持不变，原历史样本不得用新样本覆盖。通过后移除临时计划，检查最终差异，提交正式文档并推送。

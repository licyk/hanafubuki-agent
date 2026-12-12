# TUI 输入框与 Codex 行为对齐计划

2026-12-12，待实现。基线为 hanafubuki-agent `4b290910c2ef`（0.21.5）和相邻仓库 Codex `e03a04055117`。下文 `H/` 指本仓库根目录，`C/` 指 `../codex/codex-rs/`，`HT/`、`CT/` 分别指 `H/crates/tui/src/`、`C/tui/src/`。行号对应这两个版本，后续按符号定位。

快速查阅时，先看第 1 节的复现、第 2.5 节的双端对照和第 3.2 节的按键矩阵。第 4 至 7 节给出具体改法，第 8、9 节是实施顺序和验收用例。

## 1. 结论与实测

**普通活动回合已经支持插入命令。** 在 Agent 等待模型回复时，输入 `!echo now > a` 按 Enter，文件会在回复之前出现，主回合仍在工作。按 Tab 提交的 `!echo later > b` 会等到回合结束。现有内核已经能在同一回合中并发运行用户命令。当前还缺两项关键保证，输入框要能辨认用户是否明确要求执行命令，活动模型也要有机会在结束前读到插入命令的结果。

最严重的差异是普通文本可能被当作用户明确授权的命令。其次是补全抢键、Tab 直接执行斜杠命令、启动和恢复时输入类型丢失、跨本地与服务端队列乱序的风险。仅修改 Working 状态的一个判断无法覆盖这些入口。

### 1.1 怎么复现

在 Linux 上使用本地已有的 `target/release/hanafubuki-agent`（`--version` 为 0.21.5），独立的 HOME、`HANAFUBUKI_AGENT_HOME`、工作目录、tmux socket 和本地 daemon。使用 127×43 的 PTY，临时 Provider 指向回环地址的 Responses 测试端点，关闭标题生成、模型元数据发现和代理。终端、daemon、执行插件、文件系统均走实际实现。模型由测试端点控制首个响应的放行，按请求次数、文件内容和终端画面交叉判断。仅在临时目录执行下表中的无害命令。

1. 发送 `Please wait`，等端点收到请求并保持等待。逐键输入第一条命令，第二条使用带边界的粘贴，分别按 Enter、Tab。确认第一份文件已经写出、第二份还不存在，再放行首个最终回复。
2. 等排队命令完成，在空闲输入框逐个测试表内其余命令。大段粘贴由 `!echo large > e #` 加 1101 个 ASCII 字母组成。删除用例先输入 `x!echo exposed > f`，再按 Ctrl+A、Delete、Enter。
3. 先在全屏模式执行。关闭 `tui.fullscreenTranscript` 并加上 `--no-alt-screen` 再执行一次。另开全屏会话，保持模型请求未完成，逐键输入 `!echo @`，清除草稿后依次粘贴 `/status `（尾随一个空格）和 `/plan foo`，分别按 Tab，报告之间用 Esc 关闭。

| 用例 | 本项目实测 | 对齐目标 |
| --- | --- | --- |
| 活动中显式 `!` + Enter | `a` 内容为 `now`，显示 `You ran`，Working 继续 | 保留，主回合不中断、不另开回合，结果按 2.5 交给当前模型 |
| 活动中显式 `!` + Tab | 预览含 `Queued follow-up inputs`，放行后 `b` 才写入 `later` | 保留，包括排队后的撤回和重连 |
| 空闲时 `!echo tab > c` + Tab | 写出 `c` | 不执行、不清空，保留编辑，Enter 才运行 |
| 首字符为空格的 ` !echo space > d` | 写出 `d` | 按普通消息处理 |
| 输入框仅显示 `[Pasted Content 1118 chars]` | 按 Enter 写出 `e` | 展开为普通消息，绝不授权执行 |
| 删除开头的 `x` 后露出 `!` | 写出 `f` | 仍是普通消息，重新显式插入前缀才切换 |
| 工作中输入 `!echo @` | 弹出 Mentions，提示 Enter/Tab 插入候选 | 保持 Shell 模式，`@`、`$`、`/` 按命令原文处理 |
| 工作中 Tab 提交完整 `/status `、`/plan foo` | 前者立即打开报告，后者立即显示任务期间禁用 | 补全已结束，二者均排队，轮到时再解析、校验和分发 |

本项目的前六项在两种终端下结果一致，每次整组仅收到最初那一次模型请求。最后两项为全屏实测。远程协议和重连实测见 2.4。Codex 以相邻仓库的源码及其测试为准，另用本机安装的 `codex-cli 0.177.3` 做交叉实测，未将安装版视为该源码提交的构建。结果见 2.5。其他平台、未覆盖的故障和竞态列为后续验收。

### 1.2 对齐边界

- 用户应能在工作时继续编辑、提交补充指令、插入独立命令、排队、操作可用的斜杠命令、回答问题、撤回和浏览历史。按键结果取决于焦点、用户显式输入的类型和真实回合状态。默认快捷键、用户改键、提示、鼠标、读屏所见的结果应一致。
- 覆盖主会话、侧会话、可交互的子会话、父任务控制的只读视图、启动草稿、恢复页面、全屏与终端回滚模式。以 Codex 的默认行为为基准，可选编辑模式在启用时对齐。上游依赖 Cloud、实时语音、专有模型或产品服务的入口单独标明适配边界。
- 本项目的终端只负责编辑和展示。执行位置、身份、目录、权限、审批、进程所有权、会话历史、已接收的待办继续由所连接的服务端或嵌入运行时负责。保留 Kardia 命令目录、统一设置注册表、现有快捷键覆盖、跨终端的回执和后台任务存续能力。

## 2. 两条实际调用链

### 2.1 Codex 如何从编辑走到执行

| 层 | 定位 | 与本次对齐有关的事实 |
| --- | --- | --- |
| 焦点和按键 | `CT/app/input.rs`、`CT/chatwidget/interaction.rs`、`CT/bottom_pane/mod.rs` 的 `should_interrupt_running_task` | 上层先判断焦点、保护视图、快捷键帮助、选择、历史和中断。弹窗或 Vim 插入态能消费 Esc。提交和排队仅接受新按下的键，跨视图按住按键还受 `CT/activation_key_guard.rs` 保护。 |
| 草稿 | `CT/bottom_pane/chat_composer/draft_state.rs`、`CT/bottom_pane/chat_composer.rs` 的 `sync_bash_mode_from_text`、`handle_input_basic_with_time`、`current_text` | 记录 `is_bash_mode`。只有在输入确实在首位插入可见的 `!` 时才吸收它，编辑正文与显示前缀分开。导入和恢复用 `CommandPrefixHandling` 保留字面前缀。 |
| 分类 | `CT/bottom_pane/chat_composer.rs` 3299–3431、3615–3690，`CT/bottom_pane/chat_composer/slash_input.rs` | 提交前先稳定粘贴与附件，记下可见状态再展开、裁空、调整元素位置。排队意图有 `Plain`、`Literal`、`ParseSlash`、`RunShell`。首个 `!` 仅在预处理后出现时，Enter 也会返回带 `Literal` 的队列结果。这一分支在忙时等待，不能一概按普通 Enter 立即 steer。 |
| 决定时机 | `CT/chatwidget/input_flow.rs` 的 `handle_composer_input_result`、`maybe_send_next_queued_input` | 在未配置、首轮待启动、Plan 正在流式输出、切换或暂停期间暂存。输入正常时，若 `only_user_shell_commands_running()` 为真，非 `!` 的直接输入等待。取队列还检查视图焦点、断连、未确认投递、恢复、父任务控制和当前回合。 |
| 执行意图 | `CT/chatwidget/input_submission.rs`、`CT/chatwidget/slash_dispatch.rs` | 受 `ShellEscapePolicy` 控制。允许的显式命令只去一层 `!`，空命令给帮助并继续出队。独立命令和活动中命令均发 `RunUserShellCommand`。普通文字、图片、提及等构造成模型输入。侧会话初始问题、问题回答、特定重试和计划参数须沿字面分支传递。 |
| 正常消息 | `CT/app_server_session/user_message_submission.rs`、`CT/chatwidget/input_receipts.rs`、`CT/chatwidget/input_restore.rs` | 已知活动回合时用 `turn/steer`，带预期回合和客户端消息标识。明确不可引导的回合退回等待，回合已消失可转新回合，目标已变有一次有条件重试。通过投递结果和消息回显结算，保留未确认输入。 |
| 命令 | `CT/app/thread_routing.rs` 1020 附近、`CT/app_server_session.rs`、`C/app-server/src/request_processors/thread_processor.rs` 的 `thread_shell_command_inner` | TUI 对 Cloud 会话明确拒绝。常规 App Server 的 `thread/shellCommand` 校验直接输入权限和本机环境，提交操作后返回。此处的本机是 App Server 所在机器。 |
| 回合 | `C/core/src/session/handlers.rs` 的 `run_user_shell_command`、`C/core/src/tasks/user_shell.rs` | 有活动上下文时另起异步工作，复用该上下文和取消信号，按 `ActiveTurnAuxiliary` 处理，用 `inject_no_new_turn` 写入结果，不发第二对回合开始、完成事件。空闲时创建 `StandaloneTurn`，写入会话并确保落盘。两条路径均无须模型生成工具调用。 |

Codex 这里使用 `PermissionProfile::Disabled` 和 `SandboxType::None`，有自己的命令超时。它还有特定云端服务限制。**对齐输入框不应使 Hanafubuki 获得绕过沙箱的入口，也不应按是否通过网络连接来禁用 `!`。** 本项目以目标服务器的会话能力和用户权限为准。

### 2.2 本项目已有的执行路径

1. `HT/app/keys.rs` 按当前视图选择键表、处理组合键，`HT/chatwidget/mod.rs` 处理会话动作、队列编辑和中断，`HT/bottom_pane/mod.rs` 先交给顶层视图，否则交给 `ChatComposer`。`HT/bottom_pane/chat_composer/mod.rs` 的 Enter 路径先尝试斜杠命令，再在 `prepare_submission` 中用 `current_text_with_pending().trim()` 得到文本，清空编辑区并记录本地输入历史。
2. `HT/chatwidget/input_flow.rs` 的 `send_user_message` 在决定是否 steer 之前对直接提交调用 `HT/chatwidget/shell.rs` 的 `submit_shell_command`。它按文本 `strip_prefix('!')` 判定，校验图片和空指令，再发 `Op::UserShellCommand`。此时丢失了原始开头、折叠粘贴、删除操作和输入来源。Tab 在 `HT/bottom_pane/chat_composer/queue_key.rs` 另走一遍展开、裁空和清理，通过 `HT/bottom_pane/pending_input_preview.rs` 的 `QueuedInput::of` 再看首字节。两条路径都能把字面量升级为命令。
3. `HT/agent_bridge/mod.rs` 的 `AgentBridge::submit` 在无会话时先创建，有起动或唤醒操作时暂存。空闲走 `HT/agent_bridge/start.rs` 的 `Start::ShellCommand`。生产 TUI 经 `HT/agent_bridge/backend/turns.rs` 和 `HT/agent_bridge/backend/inputs.rs` 调用 `session/input/submit`，带操作 ID 和 `SessionInput::Shell`。本地 daemon 和远程使用这套协议。该文件的 `Local` 实现只在测试中编译。
4. 已有活动回合时，Bridge 异步发 `session/shell`，携带会话、回合和 generation。`H/crates/app-server/src/dispatch/turns.rs` 的带回合分支等待命令执行完再返回。客户端 `H/crates/app-server-client/src/connection/requests.rs` 特别处理这类请求，UI 不等待整个 RPC。协议也有无回合的 `session/shell` 分支，生产 TUI 独立提交走的是上一步的回执路径。
5. `H/crates/agent/src/service/turns.rs` 从会话的主工作区取目录。`H/crates/kernel/src/service/tool_execution/user_shell.rs` 校验活动回合身份，借用取消信号和 `shell_commands` 读锁，经工具计划调用 `exec_command`，标记来源为 User。独立命令补全已提交的历史项，活动命令附加独立调用 ID 的 `UserShellCommand`。`H/crates/kernel/src/service/turn/worker.rs` 和 `H/crates/kernel/src/service/turn/terminal.rs` 在正常收尾和取消时等写锁，防止迟到的命令越过回合终态。
6. `HT/agent_bridge/events.rs`、`HT/chatwidget/turn.rs` 和 `HT/chatwidget/replay.rs` 负责进度、`You ran`、结束状态和恢复。沿用一次命令一条结果，模型后续请求可读。现有 `H/crates/agent/src/tests/user_shell.rs` 覆盖 Plan 活动回合和取消，`H/crates/app-server/tests/two_agents/operations.rs` 覆盖服务端目录和两种 RPC 用法。两者均无法发现输入框把字面量判成命令的问题。

### 2.3 追加实测和状态分歧

在同一套隔离全屏环境中用文件控制命令退出，并分开做了以下几组实验。

- 让测试端点返回真实 `exec_command` 工具调用。审批界面消费确认键，确认后工具写出 `tool` 并等待。此时 Enter 执行 `!echo auxiliary > aux`，Tab 排队另一条命令。工具放行前只有 `tool` 和 `aux`。第二次模型请求包含模型工具和用户插入的命令，不含排队命令。最终答复后排队命令才写出文件。验收时还要检查输出、退出码、历史条数和取消。
- 空闲启动一条等待的 `!`，第二条 `!` 可并行执行。输入普通文字时模型请求保持为零，第一条命令退出后才发出请求。这是需要保留的正常行为。
- 当模型请求未返回，同时有一条仍在执行的用户命令，输入普通文字在当前版本进入了 steer 预览。`HT/chatwidget/shell.rs` 的 `user_shell` 标记主要描述谁启动了回合。Codex 的 `only_user_shell_commands_running` 看的是正在执行的命令集合，只要回合运行、集合非空且全部来自 UserShell，就将后续普通 Enter 排队。模型正在采样和只有用户命令在执行可以同时成立。此项需要按实际活动来源区分，不能用有无 Working 行或任意工具计数代替。
- 单独复现中断顺序。保持模型请求未返回，Enter 补充一句话，Tab 排入 `!echo tab > enqueued`，等预览中同时出现两项后按 Esc。第二次请求收到了补充消息并完成，待执行命令却回到了输入框，文件未生成。另一次带正在执行的用户命令的中断还伴随 `agent turn cancelled (-32603)`。预期主动取消应以命令终态表达，避免同一次取消再冒出通用 RPC 错误。

根因可以从以下三处对照。

- `HT/chatwidget/input_queue.rs` 以 `Waiting → Sent → Accepted(sequence)` 管理 steer，`SteeringConsumed` 后才真正移除。Esc 可以把未读补充合并为新回合，保留本机队列。`HT/chatwidget/server_inputs.rs` 另有一组已交服务端的输入。`HT/agent_bridge/steering.rs` 当前把带本地 ID 的所有投递错误收敛成 `NotDelivered`，断线丢回复和明确拒绝可能混淆。
- `H/crates/agent/src/service/inputs.rs` 的 `process_inputs` 在阻塞回合被中断时调用 `return_queued_inputs`，将尚未启动的输入标为 `Returned`。TUI 的 `apply_input_receipts` 逐条恢复到草稿，未区分 Esc 立即转发 steer 和普通取消。这也解释了为何仅测本地 `InputQueue::settle` 会漏掉问题。服务端回执由当前运行时持有，断开连接和重启进程的保证不同。
- `HT/bottom_pane/chat_composer/queue_key.rs` 在忙时仍先调用 `try_dispatch_slash_command`，已识别命令立即分发，只有余下文本再分类。把这一步简单删掉也不够。`HT/chatwidget/input_flow.rs` 将命令留在本地，消息和 Shell 可直接上送，后者可能越过前面的设置选择。`InputQueue::queue/settle` 还会置 `pending_start`，但打开报告、未知命令和空 `!` 没有回合开始事件来复位它。

一个有误导性的绿灯是 `HT/chatwidget/tests/mod.rs` 中的 `tab_queues_a_slash_command_and_dispatches_it_after_the_turn`。它直接构造 `Queued::command("/mode")`，绕过了输入和 Tab 处理，还把回合结束后仍报告“任务进行中，命令禁用”当作成功分发。现有弹窗测试只证明 Tab 能补全。修复时必须从真实的粘贴或按键事件开始，并断言最终的操作、后续队列和模型请求，不能只检查曾经进入命令处理函数。

### 2.4 远程执行与恢复中的另一处实测缺陷

用同一二进制启动 `app-server --transport websocket`，绑定回环地址的随机端口，使用临时令牌。客户端使用另一数据目录、另一工作目录和 `--connect`，不传 `-C`。让服务端的测试 Provider 保持首个请求未返回，分别用 Enter 和 Tab 提交两条标记命令，看到队列后关闭整个 TUI，再放行请求。结果如下。

- 两个文件都只在服务端工作目录出现，内容分别为 `now` 和 `later`。客户端工作目录为空，模型请求总计一次。服务端已接收的 Tab 命令在终端断开后照常执行。
- 发现文件就立即 `resume --last --connect`，以及把独立命令固定停在写出文件后、进程退出前再恢复，都能看到 `You ran`、`The command did not finish.` 和 `still running`。命令完成后又多出一条 `Interacted with`，先前那条仍留着。等待命令彻底完成再重新打开，只剩一条正确的 `You ran`。这是同一命令的显示和状态衔接问题，不能据此说命令执行了两次。
- 用受控的独立命令复测时，恢复后按 Enter 输入普通消息，预览为 `Messages to be submitted at end of turn`。新开独立命令时同样操作则落在服务端队列 `Queued follow-up inputs`。丢失 Shell 身份会直接影响输入行为。

代码与现象吻合。`HT/chatwidget/replay.rs` 重置 `user_shell`，恢复 `opened.running` 时只设置一般任务状态。历史中的独立命令在准入时已用占位结果落盘。`HT/history_cell/tool/mod.rs` 的 `new_user_shell_command` 按已结束构造，恢复时没有把活动项注册到 `running_tools`。`HT/agent_bridge/replay.rs` 的 `Replay::at` 在重叠区间只收集一般工具条目。`HT/chatwidget/turn.rs` 的 `on_tool_completed` 找不到调用时会创建名为 `tool` 的通用行，`HT/history_cell/tool/command.rs` 又将非 `exec_command` 的命令展示为终端交互。修复须让快照、补发事件和交互路由共享活动命令身份，单纯屏蔽重复事件会把占位永久留下。

### 2.5 双端对照发现的模型续答差异

用独立的 `CODEX_HOME`、工作目录和本地测试端点运行 Codex CLI 0.177.3，模型配置指向模拟的 Responses 接口。按工具清单和请求用途分开统计主回合采样与附加的结构化请求。取成功解析 `response.completed`、无重试的运行结果。

- 重跑 1.1 的输入序列。Codex 只写出 `a`、`b`，空闲 Tab 后 `!echo tab > c` 仍在编辑框中。清除此稿再继续。其余三个字面量都成为普通模型输入。输入 `!echo @` 时显示 `Shell mode`，没有提及菜单。另一次实测中，Tab 提交的 `/status ` 与 `/plan foo` 依次出现在待办中。放行后报告打开，`foo` 在 Plan 模式下发出，无须先关闭只读报告。
- 将即时命令换成 `!echo now > a && printf "output_%d" 9347`，让输出 `output_9347` 与命令文本可区分。等文件和输出出现，再放行第一条最终答复。Codex 随后发出了同一回合的第二次采样，输入中有前一条助手答复、即时命令和实际输出，没有排队命令。拦住第二次采样时 `b` 仍不存在，放行后才生成。本项目只采样一次就启动了排队命令。再手动发送 `Please inspect`，下一次请求才同时出现即时命令、输出和排队命令。
- 反过来，用文件信号让即时命令在模型已给出最后一条答复后才结束。Codex 先显示 Worked，命令完成后才出现输出。本项目在命令结束前仍显示 Working。两边本次均只采样一次，手动发下一条消息时才带上输出。这里保留本项目等进程结算再发布回合终态的约束。

源码解释了时序差异。`C/core/src/tasks/user_shell.rs` 的 `persist_user_shell_output` 调用 `C/core/src/session/inject.rs` 的 `inject_no_new_turn`。若仍可注入，`inject_if_running` 把结果作为 `PendingTurnInput::ResponseItem` 放入当前回合。`C/core/src/session/turn.rs` 在采样与工具完成后按 `model_needs_follow_up || has_pending_input` 决定是否继续，`C/core/src/tasks/regular.rs` 在收尾前再核对。若已进入 finishing 或没有活动回合，则等待必要的收尾后只记录结果。上游测试可从 `C/core/tests/suite/user_shell_cmd.rs` 和 `C/app-server/tests/suite/v2/thread_shell_command.rs` 进入。

本项目的辅助命令只调用 `commit_history`。`H/crates/session-types/src/model/conversation_item.rs` 已将结果投影为用户上下文片段。下一次请求可以读取，但 `H/crates/kernel/src/service/turn/loop_driver.rs` 检查工具、Provider、steer 和唤醒事件时，没有将这次采样尚未看到的辅助命令结果计入继续条件。`finish_completed` 同样只复核未读 steer 与唤醒事件。**另起模型回合、在同一回合继续一次采样、仅写入历史是三件不同的事。**

## 3. 先确定用户操作的结果

以下 Enter、Tab 代表默认的提交、排队动作，除明确提到物理键的菜单操作外，都应跟随用户改键。steer 指补充给正在工作的模型，排队指等前面工作结束后再处理。

### 3.1 按键判定顺序

1. 找到有焦点的会话和输入控件。任务页、配置页、命令中心、报告、审批、必答问题、帮助、搜索和编辑器各自占有焦点时，先由其消费。输入法、选择和粘贴正在组合的字符先完成归属。单次按键只产生一次动作，关闭上层后不重放到下层。
2. 先按事件时间结算到期的快速输入，刚刚粘贴的换行、制表符归正文。按键未报告增强协议时，不能依靠下一帧重绘判断是否仍在粘贴。快捷键序列、Press、Repeat 和 Release 按不同用途处理。允许移动和编辑连发，提交、排队、确认、模式切换只允许新按下。
3. 候选弹窗优先补全，Esc 只关当前层。无候选或已补全时再进入提交判断。Shell 模式不显示斜杠、文件、提及和技能补全。问题自由文本、历史搜索和普通表单禁用命令前缀解释。
4. 用当前可见模式、未展开原稿、输入来源决定类型。再展开占位、修正元素范围、裁空、过滤已删除附件、校验目标能力。在确认由草稿、队列或投递流程中的哪一方承担恢复责任后，才清空编辑区。

### 3.2 提交矩阵

| 当前状态 | 普通 Enter | 显式 Shell Enter | Tab，无候选待补全 |
| --- | --- | --- | --- |
| 已就绪，空闲 | 开新模型回合 | 开独立用户命令回合 | 普通消息等同提交，Shell 留在编辑区 |
| 模型采样、推理、工具执行、等待工具或流式回答 | 可引导则按序 steer，已进入收尾时根据明确结果转待发 | 同一回合立即执行，可连续插入多条 | 输入分别排队，保留原类型 |
| 正在执行的命令非空且全为用户 Shell | 等命令所属回合结束 | 继续在同一回合插入 | 各自等待，不尝试向独立命令 steer |
| 明确处于 Plan 模式，但未流式写计划 | 按正常回合处理 | 沿用 Plan 下允许的执行路径 | 按正常回合处理 |
| 正在流式写计划、手动压缩中、回合待准入且无可用身份 | 保留并等待 | 保留显式意图并等待，不猜回合身份 | 保留类型和相对次序 |
| 独立 `/review` | 等审查结束 | 本项目审查是子会话，父会话没有该活动身份，等待父会话可提交 | 同样等待，保留 `/review cancel` 的立即取消入口 |
| 初始连接、会话切换、恢复核对、设置正在应用 | 可编辑。已明确提交的普通输入按原目标延后处理 | 不向未经确认的目标运行命令 | 明确显示等待原因，未交给服务端前可撤回 |
| 断连、只读、父任务控制、未建会话且缺少必需配置或目标工作区 | 允许的本地命令仍可用，提交受限时保留草稿并解释原因 | 不执行、不向本机回退 | 不产生会在错误目标自动执行的待办 |
| 干净空稿，或只有空白 | 不发送 | 只有 `!` 时 Enter 显示用法，不建回合 | 空稿无动作，忙时单独的 `!` 排到队头后显示帮助并继续 |

补充规则如下。

- 与普通消息共用编辑器的 `/...` 走第 5 节。字面 `!` 通过 Codex 的 `Literal` 规则，空闲时作为消息发送，工作时排队。空文本带真实图片按模型能力处理。显式 Shell 带图片时保留本项目的拒绝和完整草稿恢复，不丢图、不上传到命令。
- `CT/chatwidget.rs` 的 `is_plan_streaming_in_tui` 只看 `plan_stream_controller`。本项目 `HT/chatwidget/streaming.rs` 已有相同入口。应区分手动压缩与活动回合内部的自动压缩，后者保留真实回合身份，按核心能否接受该操作处理。不可把 Plan、MCP 启动、单个后台终端、一个加载提示都等同于活动模型回合。
- 正式选择执行前必须已知目标。创建、唤醒、首次提交等待准入及恢复时，沿用 `HT/agent_bridge/creation.rs`、`HT/agent_bridge/start.rs` 和 `HT/agent_bridge/events.rs` 的等待与回执。若已经针对某个回合发出 `session/shell`，收到该回合已结束的明确拒绝就退回原命令供用户重试，不能自动改投另一回合。请求失联时先核对，绝不凭超时重跑。

## 4. 草稿、命令意图与恢复

### 4.1 只在一个地方决定执行类型

以现有 `ChatComposer`、`InputResult`、`Queued` 和 `UserMessage` 为基础改造。正文和附件仍由 `HT/user_message.rs` 提供，执行类型属于界面提交意图，不写进模型文本。建议将当前散落在预览和提交逻辑中的 `QueuedInput` 收回到提交模块，复用一份带类型的输入贯穿直接提交、排队和撤回。实现可调整命名，必须能表达以下信息。

| 信息 | 保存处 | 消费者 |
| --- | --- | --- |
| 编辑中的正文、光标、选区、可见前缀、字面斜杠位置、原子元素、粘贴及图片、提及目标 | 从 `HT/bottom_pane/chat_composer/history_search/draft.rs` 的 `SavedDraft` 提炼共享草稿快照。复用现有 textarea 元素，保留不可从文本重建的信息 | 历史、撤回、恢复、搜索、编辑器、撤销、启动交接和会话切换 |
| 消息、必须按字面发送的消息、显式用户命令、待解析的斜杠命令 | 一次准备得到的类型化提交。Shell 的命令体不含界面前缀，Slash 留原稿供轮到时解析 | `HT/chatwidget/input_flow.rs` 根据状态决定交付时机，Bridge 按类型构造对应请求 |
| 立即提交或请求排队，输入来自主动编辑、侧会话初始问题、问题回答、CLI 初始提示或恢复 | 入口选择既有的提交动作和解释权限，普通程序化消息默认无执行权限 | 不再让 `submit_user_message`、`QueuedInput::of` 和后端分别通过文本猜类型 |
| 原会话、回合身份、操作 ID、已接收和已消费信息 | 沿用 Bridge、`InputQueue`、现有回执和事件 | 关联成功、失败、撤回和中断，不以文本内容去重 |

- 统一 Enter、Tab 和恢复后的提交准备，移除 `HT/bottom_pane/chat_composer/queue_key.rs` 重复清空和重复记历史的分支。先取得可见前缀和草稿元数据，按需保留大段粘贴，再生成模型或命令的正文。已确认接收、明确拒绝、结果未知分别有去处。模型消息永不因服务器读取到的首字符重新进入 Shell。
- `HT/chatwidget/shell.rs` 只接收已分类的命令。独立提交、辅助命令、Tab 排队共用一次命令体提取，不再“去掉前缀、补回前缀、再去掉前缀”。`!!text` 的正文是 `!text`。空指令进入帮助路径，排队时到队头再提示。输入验证仍在现有边界执行。
- 审核 `HT/interface/mod.rs`、`HT/app/requests.rs`、`HT/app/workspace/mod.rs`、`HT/chatwidget/warnings.rs`、`HT/chatwidget/async_questions/mod.rs`。明确的交互式 CLI 初始命令和用户主动运行的命令预设保留各自原入口语义。`/side !...`、`/btw !...`、`/plan !...` 的参数、提问答案、插件产生的普通提示、恢复的普通消息不能二次解析为 Shell。嵌入和 SDK 的普通文本接口保持文本语义。

### 4.2 Shell 模式的交互细节

- 首位确实插入可见 `!` 时切换。包括逐键、短粘贴、在开头替换选区和外部编辑器明确加上前缀。在已明确的 Shell 模式向后粘贴大段参数，提交时照常展开。普通粘贴如果只留下占位，隐藏在占位内的 `!` 始终按字面量处理。
- 正文不含虚拟前缀。以高亮加粗的浅红色 `!` 替代提示箭头，显示 `Shell mode` 及当前可用的执行、排队提示，保留服务端沙箱说明。切换时同步光标、选区、原子元素偏移、鼠标命中、换行列宽与空稿闪烁点。导出到历史、外部编辑器和队列预览时仅补回一次前缀。参考 `CT/bottom_pane/chat_composer.rs` 的 `imported_text_for_textarea`、`shell_mode_footer_line` 和渲染分支。
- 光标在正文首位且无选区时 Backspace 去掉模式，留下正文。仅剩前缀时，Esc 到达编辑器则退出模式。活动回合的全局中断优先级遵循 `CT/bottom_pane/mod.rs`，不把所有 Shell 草稿的 Esc 都截获。删除、裁空、历史合并、图片删除和占位展开露出的 `!` 均不得开启模式。离开模式后按当前光标重算补全。
- `HT/bottom_pane/chat_composer/mentions.rs` 的 `sync_popups` 在 Shell 时关闭已有菜单并结束文件搜索，迟到的搜索结果不得重开。验证 `!/diff`、`!echo @file`、`!echo $name`、`!echo $env:HTTP_PROXY`、多行命令、反斜杠和引号。只比较原文，不打印真实环境变量值。
- 上游参照 `CT/bottom_pane/chat_composer.rs` 的 `tab_does_not_submit_for_bang_shell_command`、`tab_queues_bang_shell_prompts_while_task_running_without_execution`、`bang_commands_submit_literal_completion_tokens`，以及 `CT/chatwidget/tests/composer_submission.rs` 的 `hidden_shell_paste_*`、`draft_handoffs_preserve_literal_and_shell_bang`。

### 4.3 恢复时不得提升执行权限

- 同一草稿往返要保留类型和完整附件。将多个输入、问题答案和现有草稿合并成一条可编辑正文时，按原顺序重排图片、粘贴和提及，默认按字面合并。禁止把后面的消息追加到一条可执行的多行脚本中。相同长度的两段粘贴和用户手写的同名占位必须能区分，按元素身份展开，不在整段文本中查找第一个同名字符串。
- `HT/bottom_pane/chat_composer_history.rs` 目前本地存 `UserMessage`，远端读取 `Vec<String>`。`H/crates/history/src/store/query/recent_messages.rs` 把用户命令还原为带 `!` 的字符串，随后已无法区分同文的普通消息。优先从已有 `ConversationItem` 投影类型化的最近输入，贯穿 `H/crates/app-server/src/dispatch/sessions.rs`、`history/recent-messages`、`HT/agent_bridge/recent_messages.rs` 和 `HT/app_event.rs`。同文不同类型分别可召回。只提供文本、来源未知时按字面恢复，保留显式重输前缀的方式。无需重写或迁移原始历史。
- `HT/chatwidget/replay.rs` 要区分已提交历史、当前草稿与服务端待办。重放只恢复展示和可召回内容，不触发提交。本地历史仅在成功分发或有明确接收方后记录一次。保留 Ctrl+C 清稿可召回的既有特例，未知命令、被拒绝的选择和回放事件不造成第二次入史。

## 5. 斜杠命令、提及和插件

### 5.1 解析与菜单

对应上游 `CT/bottom_pane/chat_composer/slash_input.rs`、`CT/bottom_pane/chat_composer/slash_argument.rs`、`CT/slash_command.rs`、`CT/chatwidget/slash_dispatch.rs`。本项目重点改 `HT/commands/parse.rs`、`HT/commands/directory.rs`、`HT/bottom_pane/command_popup.rs`、`HT/bottom_pane/chat_composer/popups.rs` 和 `HT/chatwidget/commands.rs`。

- 名称菜单按光标所在的首行命令词过滤。Tab 优先补齐被选项，保留已有参数、后缀、图片和换行。命令词成为原子元素，光标越过分隔符后仍可正确分发。Esc 只关闭当前词的菜单，编辑命令词后再开放。键入第二个 `/` 时按上游选中项补全规则处理，路径仍可正常输入。
- `/skills` 有选中项时按 Codex 的 `selected_command_dispatches_immediately_on_tab` 处理。退出类命令的非完整前缀不能误退出，唯一匹配先补全，带尾文须保留编辑。没有高亮的部分匹配不自动执行，禁用行不参与提交。完整且不再发生补全时，忙中 Tab 返回排队意图。空闲时若菜单仍占键，遵循菜单自身的补全结果。
- 用现有命令规格提供位置参数和具名参数候选，先接入 `/raw on|off`、`/goal clear|edit|pause|resume`、`/mcp verbose|login`、`/keymap debug` 等真实支持项。参数菜单中 Tab 仅替换当前参数，替换前核对光标处词和命令身份，Enter 或改绑的提交键直接提交已写的值，Esc 关闭。参数和别名不硬编码到通用编辑器。
- 直接 Enter 解析可用命令及参数。名称中还有斜杠的路径、前面有空格的斜杠文本、一般不接参数的命令后带正文按消息处理。未知命令给出提示并保留编辑。Tab 排队时只记录待解析的原稿，不立即拒绝或执行，出队时按当时的目录确认。未知或已经失效的命令提示并让队列继续，不能转成模型请求。显式字面斜杠及隐藏粘贴中的命令不得在恢复后重新激活。
- `Choice` 及其目标已经区分内置、客户端原生插件、服务端动作。菜单、手动输入、预设、快捷键和出队共用现有目录、别名、作用域、可用性与插件故障隔离。保留已选择目标的所有者和命令名，使用现有注册身份检查，避免卸载、换服务器或同名替换后误调其他插件。只在内置规格与现有扩展契约确实不能表达目标行为时补充相应元数据，不为命令名另建白名单。

### 5.2 工作期间允许什么

`CommandSpec::during_task` 只表达一个布尔值，`refuses_during_task` 又将未完成的输入计入忙态。`/review` 的规格允许忙中调用，但 `HT/commands/review/mod.rs` 仅为取消操作放行。Codex 在 `available_during_task` 上还有 `slash_command_blocked_by_active_task`、`requires_dispatch_validation` 和作用域校验。用每个动作的实际效果确定是否消耗草稿，区分即时来源与队头来源，出队时不得因自己或队尾还有输入而拒绝。

| 类别 | 本项目处理目标 |
| --- | --- |
| 可立即查询和交互 | 保留 `/status`、`/context`、`/tasks`、`/agents`、`/diff`、`/pwd`、`/ps`、`/copy`、`/raw`、`/warnings`、`/skills`、`/mcp`、`/plugins`、`/hooks`、`/side` 等可用入口。查看界面不停止后台回合。 |
| 可在工作时调整 | `/model`、`/permissions`、`/goal`、`/presets`、`/title`、`/statusline` 等按现有服务端生效时机执行。补齐 `/rename` 工作时入口及作用域检查，服务端不允许变更时保留用户输入和具体提示。 |
| 需要空闲 | `/new`、`/clear`、`/delete`、`/fork`、`/worktree`、`/init`、`/compact`、`/recap`、`/export`、`/plan`、`/cd`、开始 `/review`。对齐 `/config`、`/theme`、`/keymap`、`/tui`、`/memories`、新增 `/vim` 的工作中限制，区分仅 MCP 启动和真正进行中的回合。直接提交说明限制，Tab 可延后。 |
| 单独检查 | `/resume` 在 Codex 虽标为可用，真实回合活动或等待启动时仍有额外限制。`/fork` 和 `/review` 在判断前保留草稿，审查还要检查后续输入。`/review cancel` 沿用本项目操作。`/archive` 应允许打开确认，明确说明会停止任务，否决不应取消任务。确认才按正确会话停止并等待终态，成功后归档，失败不切走。 |
| 参数差异 | 检查每个共有命令的 `inline_args`。补齐 `/new <名称>` 和 `/pwd <多余参数>` 的处理，后者按上游给用法。`/plan`、`/review`、`/goal`、`/side` 保留参数中的多行、提及和支持的附件。这里的两个基线都没有给 `/compact` 开放行内参数，保留配置文件中的压缩提示词逻辑。 |
| 特有命令及限制视图 | 本项目的角色、Provider、诊断、远程连接、轨迹与插件命令沿各自真实权限和副作用处理。以 `HT/commands/side.rs` 为基础复查侧会话的 `/rename`、`/archive` 和现有导航，目标只能是当前侧会话。父任务控制视图只能观察或导航。断连时展示真正可离线使用的命令。 |

实施时从 `HT/commands/mod.rs` 的 `BUILTINS` 和动态目录取得清单，逐项与上游同名或同功能命令核对，覆盖别名、传参、忙中 Enter、忙中 Tab、侧会话和失联状态。放行入口前追到实际 handler 和服务器约束。上表是分类和变更重点，不能只调整菜单里的灰色样式。

### 5.3 提及

保留已移植的统一 `@` 和 `$` 选择器，对照 `CT/bottom_pane/chat_composer/completion_target.rs`、`CT/bottom_pane/chat_composer.rs` 与 `HT/bottom_pane/chat_composer/mentions.rs`。检查文件、目录、插件、技能、MCP 和任务候选，保留本项目可提供的目标。按光标和原子边界选择词，支持类别页切换、鼠标选择和滚动、无候选时的 Enter、相邻元素间隔、中文标点替换自动空格、同名多次出现时 Esc 仅关闭当前一个。异步搜索和目录刷新须校验当前查询、会话和模式。对齐最近使用排序，保留已确认目标的绑定，不能把标签当作唯一身份。

## 6. 队列、投递和活动回合

### 6.1 谁决定能否执行

`HT/chatwidget/mod.rs` 的 `is_task_running` 包含手动压缩，`HT/bottom_pane/mod.rs` 的同名状态主要反映界面忙碌，`HT/agent_bridge/start.rs` 在服务端给回合身份前已置 `turn_running`。不能把这三个值互换。将决策收敛为根据现有状态计算的路由结果，供提交、预览和页脚共用。只增加缺失的命令来源、暂停原因及回执关联，避免再维护一组可独立变化的布尔值。

- 视图负责谁可以输入、输入类型、当前是否应延后。Bridge 负责当前连接、会话与回合身份。服务端在原有准入边界作最终决定。界面可以等待、还原或提示，不能自行宣告命令已经执行。
- 区分独立命令回合、模型回合中的用户命令和模型发起的命令。用既有活动调用 ID、来源和终态计算在执行的集合。模型执行命令结束后，即使详情尚未返回、卡片折叠，也应从集合移除。挂在 `/tasks` 的后台任务不能使输入框永久忙碌。
- 手动压缩或审查刚发出但状态事件尚未到达时也要暂停派发，失败和取消都释放等待。服务端已在 `H/crates/agent/src/wake/defer.rs`、`H/crates/agent/src/service/review.rs` 和 `H/crates/kernel/src/service/turn/mod.rs` 处理延后和空闲等待。复用这些信号，不增加轮询、固定等待或整回合时间限制。

### 6.2 保持一个用户可见的顺序

1. 沿用 `HT/chatwidget/input_queue.rs`、`HT/chatwidget/server_inputs.rs` 和 `HT/agent_bridge/inputs.rs`。同一会话的延后输入按用户提交顺序排列。队列项只有一个持有者。本机还没送出的保留可编辑草稿，服务端已接收的在 TUI 中只保留回执关联和恢复所需信息。预览、撤回和实际取下一条使用同一顺序。
2. 不跨越尚待处理的本地命令。例如用 Tab 依次排入消息 A、`/model`、消息 B。A 可立即交服务端，`/model` 轮到时才打开，B 在本机等选择取消或应用完成后再交付。明确标出“等待本终端操作”的输入。断开后，已接收的 A 继续执行，B 不能越过选择界面在旧模型上启动。绝不将含 UI 操作的斜杠命令作为 Shell 或会话文本传给后端。
3. 出队结果区分继续、等待回合、等待界面或异步操作。仅真正发起回合时置 `pending_start`。帮助、已失效命令、拒绝及不改变会话的报告可继续。设置、确认、上传、会话切换、工作目录更改和新回合等待真实完成事件。以 `CT/chatwidget/slash_dispatch.rs` 的 `queued_command_drain_result` 和 `CT/chatwidget/input_flow.rs` 的 `on_modal_or_popup_closed` 为准。取消选择、选项应用失败、插件卸载和服务器拒绝也必须有继续或恢复路径。更换会话后，原会话的剩余输入不自动转投新会话。
4. 对服务端输入继续使用 `session/input/submit`、`session.inputChanged`、`session/input/list` 和 `session/input/release`。排队传 `whenIdle`，立即提交等待准入。以会话和 `operationId` 核对，`Started` 只代表准入。保留 `Queued`、`Submitting`、`Started`、`Returned`、`Failed` 和 `Cancelled` 的区别。确认未接收、已拒绝或已退回才能还给用户编辑，失败项不能一直占着下一条投递资格。重连先读回执，已启动的输入绝不重发。
5. Shift+Left 或 Alt+Up 先进入待答问题，再取最新可编辑的待办，其次是明确退回的补充。已发出的 steer 不可撤回，未发出的可编辑。服务端项先请求仅撤回仍在排队的输入，成功才还原。若已开始或被另一终端撤回，刷新列表并保留当前草稿。对照 `CT/chatwidget/input_restore.rs` 的 `pop_latest_queued_composer_state`，避免当前本地队列总是先于服务端列表。

### 6.3 中断、竞态与恢复

- **steer 的确认。** `H/crates/kernel/src/service/turn/loop_driver.rs` 在消费时发 `SteeringConsumed`，`H/crates/kernel/src/service/turn/terminal.rs` 在正常收尾前检查未读输入，`H/crates/kernel/src/service/turn/cancellation.rs` 会清空未读项。保留本项目按序列确认的优势。允许消费事件先于 RPC 返回，迟到回执按原回合结算。已消费的只显示一次，明确未送达的合并在下一轮普通待办之前，答案和附件按原顺序保留。区分服务端明确拒绝与网络结果未知。已知序列时可对照 `AgentTurnSnapshot.last_consumed_steering_sequence`，拿不到序列且投递结果不明时留待核对，不把任意网络错误当作未送达自动重试。
- **Esc 要立即转发未读补充。** 以 `HT/chatwidget/input_queue/tests.rs` 的 `esc_with_steers_waiting_sends_them_at_once_and_keeps_the_queue` 为端到端目标。发取消前记录此次操作所针对的回合和当前终端排队的 ID、次序。等待对应终态和在途 steer 结算。服务端返回 `Returned` 时，命中这次“中断并发送”的条目按原类型保留在队列，先启动合并后的未读补充，确认旧条目已退回、旧回执已处理后再按序提交后续工作。只对确已退回的条目分配新的操作 ID，`Started`、未知和其他终端的条目不能复制。两种事件到达顺序都要通过。若没有未读内容、取消被拒或终端已失去归属，重新核对实际状态，不能据此自动执行命令。
- **普通取消。** Ctrl+C 先交给当前视图、历史搜索或非空草稿。确实取消任务时，或 Esc 中断且无待发补充时，恢复未发送内容到现有草稿之前，不自动交付。审查持有消息时 Esc 先提示，Ctrl+C 或 `/review cancel` 明确取消。独立命令中断沿用进程清理，辅助命令随所属回合取消。服务端可确认的预期取消映射为一次取消终态，其余命令失败继续展示，不能按错误码 `-32603` 一概吞掉。
- **刚刚读到的补充。** `CT/chatwidget/rendering.rs` 的 `finish_steer_hint_draw`、`CT/chatwidget.rs` 和 `CT/chatwidget/interaction.rs` 的 `ignore_late_interrupt` 共同保护一个窗口。只有最后成功绘制的画面确实提示可按 Esc 立即发送，而该回合最后一个等待项此刻刚被消费，才拦截一次迟到的中断并短暂提示。下一次有效绘制刷新状态，随后真的中断仍可用。用绘制、消费和按键顺序测试，不设全局冷却时间。
- **活动 Shell 没有普通输入回执。** `H/crates/app-server-protocol/src/payload.rs` 的 `SessionShellParams` 只有会话、命令和可选回合。不要把回合 ID 当作多条并发命令的唯一标识。最小补充是在准入时让操作与实际调用 ID 可关联，沿已有活动快照和事件返回，区分命令还没被接收、执行中及已结束。若无法确认旧请求结果，提示核对会话，绝不自动重投。保留 `session/shell` 已有的工作等待语义，无须引入第二套执行器。

### 6.4 重连后的活动命令

- 在服务端从已有的回合种类和执行状态投影独立 Shell 身份、活动命令 ID 和来源，和恢复快照一起提供。复用 `H/crates/kernel/src/service/state/snapshots.rs`、`H/crates/session-types/src/model/turn.rs`、`H/crates/agent/src/service/presentation.rs` 与 `HT/agent_bridge/backend/presentation.rs`。只有快照缺少的字段才扩展。不能靠命令文本、固定输出字符串、退出码为空或时间为零猜测是否仍在运行。
- 把正在执行的历史占位恢复成按会话、回合和调用 ID 关联的活动行，登记到实时更新使用的同一集合。对已完成的历史行过滤重叠开始事件，对尚未完成的行允许进度和终态继续到达。完成后就地替换输出、退出码和耗时，停止计时和闪烁。若回合终态早于详情返回，按同一 ID 完成最后一次展示合并。历史翻页、分组折叠、后台会话和断开后再恢复都不得产生第二行。
- 恢复独立命令时，后续消息直接进入服务端排队路径。恢复模型回合中的辅助命令时，保留模型回合身份，按照当时的执行集合决定下一次 Enter。失联只结束客户端等待，不能把后台执行标成已取消。

### 6.5 将辅助命令结果交给正在工作的模型

2.5 的缺口在核心。仅改 TUI 或在 `ToolCompleted` 后由 TUI 自动发一句话，会让断开后的行为不同，还可能多跑一轮。以下设计保留已有工具执行、预算、取消和持久化边界。

1. 区分 `TurnKind::Regular` 上的辅助命令和 `TurnKind::UserShellCommand` 上的所有命令。后者无论并发几条都只写历史，不调用模型。前者完成时生成现有的 `ConversationItem::UserShellCommand`，按调用 ID 只保留一份。失败且有真实命令输出时也交给模型，准入失败不能伪造执行结果。
2. 在 `H/crates/kernel/src/service/mod.rs` 的 `TurnRecord` 与现有分阶段提交中表达“本次采样还没读到的命令结果”。建议借鉴待处理 steer 的交付点。第一份请求尚未取历史快照时已写入的结果，直接随该请求交付。对请求取快照后到本步结束前完成的结果，在当前回合暂存已经规范化的条目，采样响应和本步工具结果提交后再作为用户上下文依次追加，避免把后来的命令放到本次助手答复之前。沿用 `H/crates/kernel/src/service/persistence.rs` 的提交和回滚，未入正式历史的结果纳入现有回合持久化与恢复。交付时原子地移出待处理项并写入历史。不要把可执行的命令文本存成一条待重跑请求，不能伪造 steer 序号或消费通知。
3. `H/crates/kernel/src/service/tool_display.rs` 当前从历史读详情。结果等待模型交付时，可按当前会话、回合和调用 ID 从相同的已提交待处理项获得详情。即使模型长时间不返回，命令结果也要立即可见，重连同样可见。历史游标指定旧修订时仍按该修订读取。恢复、取消、失败和服务端重启要能收存已经执行的结果，避免漏记、重记或重跑。检查 `H/crates/session-types/src/conversation.rs`、`H/crates/kernel/src/service/recovery/helpers.rs` 的回合恢复，旧记录无此信息时按空处理。
4. 在 `H/crates/kernel/src/service/turn/loop_driver.rs` 现有继续判断处合并未读命令、模型工具、Provider 继续、steer 和唤醒原因，复用 `AgentFollowUpReason::PendingUserInput`。同一步完成多条命令只需一次后续采样。已有工具往返时共用下一次请求，避免再补发一次。检查 `H/crates/kernel/src/service/sampling/request.rs` 的 `begin_sampling`、请求重试和压缩，保证该次模型请求确实包含应读的结果。本项目的会话投影按实际输出和现有截断策略处理，不重复扩展或截断。
5. 以正常模型回合是否还接收输入为界。在最后一次继续判断与开始收尾之间按现有会话锁结算已到结果，避免检查后漏掉刚提交的结果。模型已结束、只在等待命令退出时，迟到的结果仅记录，不能以 `shell_commands` 仍持有读锁为由再启动采样。取消、失败、已触发的显式预算限制也不能被命令结果重新激活。沿用 `H/crates/kernel/src/service/turn/worker.rs`、`H/crates/kernel/src/service/turn/terminal.rs` 等待已准入进程结算的保证，收尾后再让 Tab 待办启动。最终答复 ID、工具折叠、计时和轨迹应以真正的回合结算为准。

## 7. 输入框其余行为

### 7.1 文本编辑与快捷键

- 对照 `CT/keymap.rs` 的 `built_in_defaults`、`CT/keymap/bindings.rs` 和 `CT/bottom_pane/textarea/editing.rs`。本项目已有 `HT/keymap/actions.rs`、`HT/keymap/catalogue.rs`、`HT/keymap/resolve.rs`、`HT/keymap/spec.rs`、`HT/keymap/chords.rs` 和 `HT/bottom_pane/textarea/keys.rs`。保留其解析、冲突检测、平台差异、AltGr 和组合键能力。把提交、排队和编辑的优先级落实到状态处理，避免硬编码第二套快捷键。
- 保留 Enter 提交、Shift+Enter 或 Alt+Enter 换行及可区分的 Ctrl+J、Ctrl+M，按上游默认移除额外的 Ctrl+Enter 换行，原有显式绑定继续可用。补齐 Ctrl+Shift+Backspace/Delete 按词删除、macOS Cmd+Backspace 剪切到行首和可改绑的整行剪切。普通编辑器处理方向键、Home/End、按词移动、删除、Ctrl+U/K 剪切和 Ctrl+Y 粘回。中文、组合字符、Emoji、宽字符、折行、元素边界和选区使用同一组光标规则。当前 `HT/bottom_pane/textarea/mod.rs` 的 `set_text_clearing_elements` 还会清除剪切缓冲。分离清空草稿和清空剪切缓冲，确保剪切、执行命令或提交、再粘回可用，敏感字段不共享此内容。
- 补上普通编辑的撤销与重做，参考 `CT/bottom_pane/chat_composer/edit_history.rs`。连续键入和连续退格各成一组，停顿、移动或换操作分组，粘贴、选区替换、附件、补全、交接、恢复各自能撤回。提交后结束当前草稿的撤销历史。参考上游的步数和字节双预算，限定实际保留的快照开销，避免为每个按键复制大段内容。预算不得限制输入或回合长度。
- 对齐默认键位。撤销为 Windows 的 Ctrl+Z、其他系统的 Alt+Z，macOS 另有 Cmd+Z，全平台 F7，重做加 Shift。Shift+↑/↓ 与 Alt+句点、Alt+逗号调整思考强度。Shift+Tab 在空闲且无弹窗时切换模式。空稿左键打开命令中心，明确的编辑键覆盖生效。保留已有可用的会话导航、双 Esc 回溯、Ctrl+D 空稿退出与 Ctrl+C 二次退出条件。
- Codex 的 Ctrl+O 用于复制，H 默认为切换思考展示。建议将默认按键对齐复制，依次处理有效选择和最近答复，原操作保留为可改绑动作，帮助和正式文档说明迁移。对照 `CT/app/input.rs` 的 `handle_shared_app_keymap_action`。保留 Ctrl+T 打开对话记录、Ctrl+G 外部编辑器、Ctrl+/ 侧会话、F3 搜索与 F4 聚焦工具组。补齐 Ctrl+L 清理终端显示、Alt+R 切换原始输出和 F2 打开警告。Ctrl+L 不清除会话历史，Ctrl+/ 的默认绑定仍在时兼容报告为 Ctrl+7 的终端。已有显式映射、显式解绑和当前插件注册不被新默认覆盖。不要在 Windows 把 AltGr 的字符输入吃掉。
- 可选 Vim 模式参考 `CT/bottom_pane/textarea/vim.rs`、`CT/bottom_pane/textarea/vim_commands.rs`、`CT/bottom_pane/textarea/vim_counts.rs`、`CT/bottom_pane/textarea/vim_search.rs` 和 `CT/bottom_pane/chat_composer/vim_register.rs`。补齐 Insert、Normal、Replace、移动、计数、删除复制修改、文本对象、查找、寄存器、重复、撤销和搜索。启用后的新草稿按上游测试从 Insert 开始。Normal 的 Ctrl+R 重做，Insert 的 Ctrl+R 搜历史。普通文本中 `/`、`?` 的搜索和空稿命令入口分开，空稿 Normal 下 `!` 进入 Shell 编辑。未完成的操作符先消费 Enter，Esc 先离开编辑子状态。多次复制含附件的内容必须分配独立元素并重排标签。

### 7.2 粘贴、附件与外部编辑器

- 比较 `CT/bottom_pane/paste_burst.rs`、`CT/bottom_pane/chat_composer/paste_input.rs`、`CT/bottom_pane/chat_composer_enter_tests.rs` 和 `HT/bottom_pane/paste_burst.rs`。二者已有相同的主要时间参数。要修的是事件顺序和缓冲归属，不能靠加长延时。按事件的时间戳结算过期字符，必要时显示暂存字符预览，`!` 等特殊前缀先完成判定。快速粘贴中的裸 Tab 要在弹窗分发前处理，尾部换行和下一行缩进一起保留。普通改键、显式粘贴和失焦交接先结算暂存字符。
- 保留带边界粘贴、无边界终端、中文输入法、CRLF 规范化和超过 1000 字符的折叠占位。关闭连发检测仅影响无边界检测。按上游补齐普通提示中 `> ` 多行引用续写，Shell 原文、搜索查询及专用表单不套用。测试不依赖真实睡眠，控制事件时间与绘制时机。
- 对照 `CT/bottom_pane/chat_composer/attachment_state.rs`、`CT/bottom_pane/chat_composer/image_paste.rs`、`CT/chatwidget/image_submission.rs`。本项目从 `HT/bottom_pane/chat_composer/attachments.rs`、`HT/app/paste_image.rs` 和 `HT/user_message.rs` 扩展。保留 Ctrl+V、WSL 的 Ctrl+Alt+V、文件路径粘贴和文本回退。补齐服务端已有附件行的选择、删除、重新编号、纯图片发送和终端支持时的预览。限制以现有会话及模型协议为准。模型不支持图片时保留完整输入，不能把图像路径当成远程机器上的同名文件。
- 剪贴板读取、图片解码、上传和慢速文件探测移出按键路径。沿用附件上传接口，按会话、草稿和插入目标关联。读取中可继续编辑，允许与目标不重叠的编辑，提交须等待附件准备好。切会话、删除目标或取消后迟到的结果不能覆盖新输入。受控暂存文件在历史、待发、撤销或可重试输入仍引用时不能提前删除，最后一个所有者释放时清理。
- `HT/app/external_editor.rs`、`HT/bottom_pane/chat_composer/external_editor.rs` 已有 Ctrl+G。检查打开前暂存字符、文本导出与导入、附件变动、外部编辑器失败和终端恢复。显式增加或移除 `!` 后正确切换模式，原样返回的字面前缀不升级为命令。外部编辑期间后台回复到达也不能覆盖原稿或立即执行返回的文本。

### 7.3 输入历史、搜索与回溯

- 对照 `CT/bottom_pane/chat_composer_history.rs` 的 `should_handle_navigation`、`CT/bottom_pane/chat_composer/history_search.rs`，复用 `HT/bottom_pane/chat_composer/history_navigation.rs` 和 `HT/bottom_pane/chat_composer/history_search/mod.rs`。空稿，或原样召回且光标在全文开头或结尾时，↑/↓ 可遍历历史。已改动或光标在中间时仍按多行编辑移动。Shell 的逻辑光标要计入虚拟前缀。在历史两端、从本地切到持久化历史和返回原草稿时，检查重复项和元素完整性。
- Ctrl+R 开始反向搜索，先保存原稿，不直接展示最后一次提交。Ctrl+R 或 ↑ 向旧，Ctrl+S 或 ↓ 向新，前后搜索应可分别改绑。输入和粘贴仅修改查询，即使看似路径、附件或命令也不解释。换行和 Tab 在页脚可见，按原值匹配。加载中、无匹配和已匹配分别呈现。Enter 只将有效预览放入编辑区，Esc、Ctrl+C 取消。异步返回不能覆盖已经编辑的内容。搜索中后台退回的内容更新保存稿，不挤掉预览。取消时恢复更新后的草稿及其编辑状态，接受匹配则使用选中项。
- 与 `HT/app/backtrack.rs` 的双 Esc 回溯分开。只能在空稿、空闲且上层无人消费时进入回溯，按住 Esc 不得掉入下一层。选择旧消息后按原有回滚确认和服务端结果恢复输入，保留原类型，不能凭第一字节执行旧消息。

### 7.4 异步提问和阻塞提示

- 参照 `CT/chatwidget/questions.rs`、`CT/bottom_pane/async_questions/input.rs`、`CT/bottom_pane/chat_composer/inline_input.rs` 和 `CT/chatwidget/tests/questions_tests.rs`。本项目 `HT/chatwidget/async_questions/editor.rs` 直接使用 TextArea，返回上一项和跳过仍采用固定 BackTab、Ctrl+S。将其接入编辑器现有能力，用受限文本模式复用换行、选区、粘贴和撤销。保留数字选项、备注、翻页和鼠标操作，展示当前生效的快捷键。自由回答里的 `!`、`/`、`@`、`$` 都是字面文本。
- Shift+← 或 Alt+↑ 从主编辑区进入未答问题并向前切换，越过最后一题时才尝试取回最新待办。Shift+→ 或 Alt+↓ 向回切换，越过首题回到主编辑区。Ctrl+] 跳过当前题，Esc 默认收起并保存答案。若关闭此行为，按上游的问题中断动作处理，Vim 编辑状态仍优先。Enter 按题推进，完成时送出补充，Tab 提交时排队。工作中从主编辑区执行 `!` 不应清空待答题。
- 经 `HT/chatwidget/async_questions/mod.rs` 处理问题失效、取消、未送达和退回，按题保留问题引用和答案，合并到现有稿时遵循 4.3。与 `HT/bottom_pane/request_user_input/`、审批和必答表单区分。后者保持各自的协议和焦点，确认、取消、粘贴和重复键都不能落到主回合。

### 7.5 冷启动、切换和断连

- `CT/startup_draft_input.rs` 在初始化前只允许安全编辑，`CT/chatwidget/input_restore.rs` 的 `restore_startup_draft_when_ready` 等待保护视图和环境准备，`prepare_startup_submission` 再走正常排队解析。上游临时编辑器不能显示 Shell 模式，带 `!` 的命令必须在完整输入框再确认。
- 本项目 `HT/bottom_pane/chat_composer/startup.rs` 已允许提前编辑和暂存一次提交，直接排除了 `/` 和 `!`。使启动确认绑定所见的草稿，确认后继续编辑不能把修改追加到已确认的命令中。显式斜杠命令在交接后按正常排队规则处理，Shell 保留可见前缀等再次确认，字面量保持字面。Esc 撤销待交接提交，保留其后的编辑。覆盖慢启动、首次配置、审批、已指定 CLI 提示、初始图片、恢复或选会话失败。不要为此阻塞首帧。
- `CT/bottom_pane/chat_composer/reconnect.rs` 区分 `Disconnected`、`UnavailableThread` 和 `DraftHandoff`。本项目沿用当前连接和只读状态，断连时保留目标会话、草稿和仍有效的本地菜单选择，切换中只编辑。失去直接提交权时禁用执行动作并说明原因。重连后先核对待办和运行快照，再接收新的提交。草稿随会话保存，不允许父子会话、侧会话或两个终端互相领取未交付的输入。

### 7.6 鼠标、布局与快捷键帮助

- 参考 `CT/bottom_pane/chat_composer/composer_layout.rs`、`CT/bottom_pane/chat_composer/mouse.rs`、`CT/bottom_pane/textarea/mouse.rs`、`CT/app/right_click_paste.rs`。本项目 `HT/bottom_pane/textarea/layout.rs` 的 `wheel` 移动光标。改为滚动输入区视口，保留光标与选区，下一次键盘移动或编辑时跟随光标。点击定位，双击选词，三击选逻辑行，拖动扩选。选中后复制、输入替换、删除、Esc 取消均要尊重元素边界。先处理现有选区，再判断是否由本应用接管右键粘贴，终端已处理的粘贴不能重复插入。
- 用 `HT/bottom_pane/chat_composer/render.rs` 的同一份布局做绘制和 `HT/app/mouse.rs` 命中。测量时包含虚拟前缀、宽字符、已折行输入、附件、问题、待办、模式行和候选框。全屏时弹窗在可用区域内展开，避免让正文和光标跳动。缩放和左右栏动画中每一帧都要能点击所见目标。终端回滚模式尊重原生选择和项目的鼠标接管设置。
- 参照 `CT/bottom_pane/chat_composer/passive_hints.rs`。窄屏优先显示当前模式和可用动作，必要时分两行、缩短或省略次要状态。区分 Enter 发送、补充、执行，Tab 排队、补全，以及 Esc 撤回、关闭或中断。空输入保留现有 `tui.composerStars` 开关和主题，预览、搜索、附件及模式前缀不算空稿。为读屏保留等价文字提示，不能只靠颜色或动画区分模式。
- 将 `HT/bottom_pane/footer/shortcut_overlay.rs` 与 `CT/bottom_pane/shortcut_overlay.rs` 对照。空稿 `?` 打开分组列表，可切换键盘图和修饰键层。依次从 Tab、F1 到 F12 中挑选可用键，避开有效映射和组合键前缀，空稿排队动作不构成冲突。窗口不足时保留列表。沿用统一 `key_hint`、真实改键和显式 Esc 关闭，验证工作中打开、关闭帮助不会中断任务。正文里的问号仍输入正文。

### 7.7 设置、平台和能力

沿用 `H/crates/settings-types/src/terminal.rs` 的 `AgentTuiPreferences` 及补丁、`H/crates/config/src/tui.rs` 的设置描述、`read_tui` 和 `patch_document`。建议下列配置按对应交互的实施阶段一起接入，默认值参照 `C/config/src/types.rs` 和 `C/core/src/config/mod.rs`。

| 建议配置 | 默认值与实际含义 |
| --- | --- |
| `tui.disablePasteBurst` | `false`，保留无边界快速粘贴检测。切换前先结算已有缓冲。 |
| `tui.vimModeDefault` | `false`，指定默认编辑模式。运行中切换沿用命令和快捷键入口，保留当前草稿。 |
| `tui.questionEscBack` | `true`，Esc 收起异步问题，保留答案。 |
| `tui.rightClickPaste` | `auto`，可选 `on`、`off`。自动按终端及 Windows、WSL、Linux 能力处理。 |
| `tui.copyOnSelect` | `auto`，可选 `always`、`never`，显式复制始终可用。 |
| `tui.copyOnSelectClearSelection` | `false`，只影响自动复制确认成功后的只读区域，编辑区选区不跟着清空。 |
| `tui.mouseScrollSpeed` | 默认倍率 1，沿用平台滚轮处理，输入区与会话区按各自滚动消费事件。 |

经统一注册表提供类型化输入、选项、重置和说明。沿用服务端配置的读写边界，终端能力检测、剪贴板和外部编辑器在 TUI 所在机器执行。检查当前会话设置应用路径、`HT/app/workspace/settings.rs` 的 `apply_display_preferences`、`HT/commands/keymap/mod.rs`、新会话和恢复。切换设置不丢已挂起的草稿，设置损坏仍逐项回退。已有别名和命令由项目目录提供，不照搬另一套配置文件。

Codex 的语音录入、F8/F9 实时语音控制、Cloud 环境选择和特定模型的提示装饰取决于相应后端或产品能力。逐项检查本项目是否具有相同动作。已有动作接入当前焦点、按键和帮助，缺少提供方的动作保持不可用且不抢键，不为输入框改造新增外部服务。项目的远程 daemon、插件命令和独立终端仍使用本项目的实际能力。

## 8. 按依赖顺序实施

每一步带对应测试，先用当前代码复现差异，再让该步测试通过，独立提交。优先完成能防止误执行、保证工作中插入和恢复的步骤，然后再扩展编辑器。序号对应第 9 节的验收分组。

| 步骤 | 范围与改动 | 完成标志 |
| --- | --- | --- |
| P1 | 第 3、4 节。合并 Enter、Tab 的草稿准备。显式 Shell 模式、虚拟前缀和提示，命令与字面消息经预览、提交和撤回保持类型。扫清从文本再次猜命令的调用。 | 1.1 前七项通过。空闲 Tab 保留 Shell，工作中 Enter 立即执行、Tab 等待。所有非授权来源都无命令副作用。 |
| P2 | 第 4.3、7.3 节。统一草稿往返与合并，补最近输入的来源投影、历史浏览、搜索和回溯。 | 相同文字的命令和消息分别可召回，旧数据、旧服务端和无法识别的记录只按已知来源恢复。搜索取消和多项撤回不丢稿。 |
| P3a | 第 2.2、2.5、3.2、6.1、6.4 节。贯通活动回合身份、命令来源、准入和快照。修复恢复时占位、活动事件与终态合并。 | 通过独立命令、辅助命令、模型命令共存、先完成后回执及运行中恢复。任意同文并发命令各有唯一结果，命令身份决定后续输入路径。 |
| P3b | 第 6.5 节。补齐辅助命令结果的提交、展示、模型续答和收尾边界。 | 复现 2.5 两种先后顺序。只在有未读结果且回合仍接收输入时继续，同一结果只记一次。 |
| P4 | 第 6.2、6.3 节。解决本地和服务端顺序、队头释放、撤回、未读补充结算、Esc 中断与预期取消。 | 按回执和终态推进，无须定时重试。2.3 的中断能先发送补充再执行原排队命令，普通取消恢复可编辑内容。回复丢失不会重复启动。 |
| P5 | 第 5 节。将命令名称、参数、提及、预设、别名和插件接入同一焦点、可用性和排队规则，修正旧测试。 | 1.1 的两条斜杠命令都能延后，前后还有待办时顺序正确。命令目录按项有测试，不可用的命令和失效的插件不被误送。 |
| P6 | 第 3.1、7.1、7.2 节。接通统一键表、重复键保护、无边界粘贴、基础编辑、引用、剪切、撤销重做和外部编辑器。 | 改键和真实终端的输入事件一致，IME、慢首帧、连续粘贴、补全、附件与恢复后的编辑可往返。 |
| P7 | 第 7.2、7.6 节。异步图片、服务端已有图片、鼠标选区、滚轮、布局与帮助，保留全屏和回滚模式。 | 在窄屏、侧栏和焦点切换中命中准确。等待图片时输入流畅，提交与取消均不丢附件、不重复上传。 |
| P8 | 第 7.4、7.5 节。问题编辑和导航、保护视图、启动和重连交接。 | 提问、审批、历史和帮助各自消费按键。启动确认不越过目标和保护视图。切换、断连和再连接不误投。 |
| P9 | 第 7.1、7.7 节。接入可选 Vim 模式及其按键、帮助和所有草稿交互。核对各阶段设置注册、热更新、平台与能力差异。 | 默认关闭时标准编辑无变化。开启后模式、寄存器、撤销、搜索、问题编辑和 Shell 相互切换可用，重启和恢复遵循配置。 |
| P10 | 逐项复核，再执行 9.2、9.3。修正缺项，更新正式文档。 | 共有行为有测试或实测证据，项目特有差异有明确说明。完整验证通过后再移除本计划。 |

实施注意事项如下。

- 先扩展现有类型和接口，复用 `SessionInput::Shell`、进程所有权、待办回执和历史条目。需要新字段时，沿对应的 kernel、会话类型、门面、协议、客户端和 TUI 同步变更。在实现前核对旧 daemon 与新 TUI 可共存的版本协商。旧端缺少来源或活动身份时保持可编辑、提示能力限制，不转换为隐式执行。不要借此重写全部历史、增加持久化待办系统或再建一套命令执行路径。
- 直接移植 Codex 代码的文件按来源保留修订号和 Apache-2.0 说明，核对 `H/architecture/notices-policy.toml`、`H/NOTICE` 与贡献指南。按现有模块边界拆分焦点、草稿、候选和投递逻辑，生产代码不照搬上游的内联测试或 `#[path]`。只在对应的动作完成后注册默认键和设置。
- 失败测试必须区分项目语义与上游语义。保护服务器权限、进程归属、工作目录、审批、身份和历史完整性的测试继续成立。若新行为与现有测试预期冲突，先确认实际入口，记录改变原因，再更新断言。只有预期的模型可见内容变化才重建对应 golden 并审核差异。

## 9. 验收方案

### 9.1 回归矩阵

输入框测试用真实 `KeyEvent`、粘贴、鼠标和绘制事件。会话测试检验发出的操作、预览和草稿。服务端测试核对回执、历史、模型请求、进程和实际文件。每种结果至少验证预期动作和最容易误触的另一动作。避免只用截图判定执行。

| 分组 | 必测操作 | 可判定的结果 |
| --- | --- | --- |
| P1 | 按 1.1 重跑，增加开头短粘贴、显式前缀后追加长粘贴、只含 `!`、`!!`、删除元素露出前缀、前导空格、同名占位、撤销与恢复 | 只在显式命令路径出现 `SessionInput::Shell` 或 `session/shell`。字面量在请求中原样出现，未产生文件。空闲 Tab 不改变 Shell 草稿，无模型调用。 |
| P2 | 同文命令和文本连续提交，切会话、上下键、搜索、撤回、重连、回溯，加载时退回问题及附件 | 同文不同类型互不混用。元素、选区和光标正确，恢复本身不发请求。已有历史样本继续可读。 |
| P3a | 模型采样、流式最终答复、真实工具运行、Plan、计划流、压缩、审查、独立命令、仅用户命令、混合命令分别试 Enter 和 Tab | 按 3.2 得到唯一结果。主回合不会多出开始或结束事件，模型后续请求可读已完成命令。成功、非零退出、拒绝和取消有各自终态。 |
| P3a | 独立命令和两条同文辅助命令分别在准入后、执行中、结果写入后重连，重复发重叠区间事件 | 每个调用只有一条正确来源的记录，恢复后立即可按真实状态输入。终态停止计时、闪烁，刷新、翻页和折叠不改变结果。 |
| P3b | 等待模型时插入有唯一输出的命令，分别先放行命令、先放行最终答复和让工具触发下一次采样。再测多条并发、非零退出、中断及恢复。 | 命令先完成时首答后再采样一次，内容顺序为本步答复、命令结果。排队命令在第二次采样后才运行。工具已触发继续时不多采样，收尾后才完成的命令不重开回合。 |
| P4 | 先 steer 再 Tab，Esc 与 Ctrl+C 分别执行，交换消费、回执、终态的顺序，模拟已画出的 Esc 提示刚过期 | 已读不重发，未读按原序结算。主动中断并发送与普通取消结果不同，迟到的 Esc 不误杀回合，后续中断仍正常。 |
| P4 | 双客户端撤回与开始同时发生，提交后丢回复、操作 ID 重试、服务端断连和重启 | 以服务端回执为准，未知结果有提示。已经接收的工作在客户端退出后继续。无重复 Shell，无跨会话投递，无权终端不能改变任务。 |
| P5 | `/stat` 后两次 Tab、`/status `、`/plan foo`、未知命令、路径、隐藏斜杠、参数候选和插件突然卸载 | 区分补齐、入队、真正执行和失败。验证“消息 A → 选择模型 → 消息 B”确认、取消、失败三种分支实际使用的模型。最后一项之后仍可继续输入。 |
| P6 | Enter、Tab、Esc 按住跨视图，改键、解绑、组合键和 AltGr，粘贴跨慢帧、弹窗内 Tab、结尾换行、CRLF、宽字与引用 | 单次动作不重复，正文不漏字符。撤销重做保留原子元素。剪切、提交、粘回与外部编辑器成功或失败都能继续编辑。 |
| P7 | 多图、仅图、图片读取中删除或切会话、纯文本回退、鼠标选区、窄屏、帮助、原生回滚 | 图片对应正确文件和标签，远程不读错路径。滚动不改变插入点，按键提示与实际按键一致。关闭帮助后主任务仍运行。 |
| P8 | 带命令前缀的问题答案、未答问题与待办并存、阻塞审批、慢启动、启动中更改草稿、失联、切换主/侧/只读会话 | 输入只归当前控件，任何确认均不替另一操作授权。重复打开和关闭不丢答案，旧搜索和异步响应不影响新会话。 |
| P9 | Vim 开关、各种模式、局部与全局键冲突、寄存器重复粘贴，改设置后新建、切换、恢复或重启 | 默认值、显式覆盖、清除覆盖一致。新设置出现在注册表和配置界面，活动与挂起输入均无丢失。没有后端能力的动作不消费按键。 |

优先扩展 `HT/bottom_pane/chat_composer/tests.rs`、`HT/chatwidget/tests/mod.rs`、`HT/chatwidget/input_queue/tests.rs`、`HT/agent_bridge/replay/tests.rs`、`H/crates/history/src/store/tests/recent_messages.rs`、`H/crates/agent/src/tests/user_shell.rs` 和 `H/crates/app-server/tests/two_agents/input.rs`、`H/crates/app-server/tests/two_agents/operations.rs`。涉及多层的断言必须走一次真实服务端。用可控响应、文件放行信号或测试时钟触发目标状态，避免靠猜测延迟通过。

### 9.2 实机复测

1. 用改动后的 CLI 和同一构建的独立 daemon，按 1.1 的隔离方法重跑。将回环 Provider 设为默认，设置 `disabledPlugins = ["titles"]`、`modelMetadata.discovery = "off"`、`network.proxyMode = "disabled"`，关闭更新检查。等到首个 Responses 请求真正到达再输入。用带边界的粘贴和逐键输入分别验证。补测无边界快速粘贴和输入法。放行时返回一条正常的最终答复并结束流。
2. 重跑 2.3 和 2.5 的工具交错、续答和 Esc 用例。工具写出开始标记后等待放行，审批只确认测试目录的预期操作。用独立输出文件记录执行先后，检查下一次请求中历史项的来源、次数和结果。再用追加写入的方式逐次计数，以便识别重复执行。不要把模型请求总数固定成一次，字面消息和未读命令结果都可能产生后续请求。
3. 分离两侧工作目录和数据目录，启动 `app-server --transport websocket --bind 127.0.0.1:0 --token-env TEST_TOKEN`，仅向测试进程提供临时凭据。客户端使用 `--connect`，执行 2.4 的离线队列用例。另开独立命令让它写出开始标记并等待放行。关闭 TUI，在放行前以 `resume --last --connect` 重新连接，提交普通消息，再放行。验证一条 `You ran` 从运行中变到终态，待办和新开独立命令时相同。最后再次恢复核对持久化历史，在命令行与界面中均不泄露令牌。
4. 比较 Linux 全屏、终端回滚、Windows Terminal 与 WSL、macOS 的真实按键、剪贴板和输入法。用项目支持的不同键盘协议和终端复核容易混淆的 Enter、Tab、Ctrl+M、AltGr、Esc 和粘贴边界。可运行参照版本时，对同一输入序列做双端 PTY 对照，按交互结果比对，排除不同品牌、布局和时间造成的画面差别。按实际可用平台记录覆盖范围。
5. 只在临时工作区产生标记文件。使用测试专属数据根、端口和终端，结束后核对进程退出并清理。测试报告仅留必要状态、计数和脱敏结果，不把真实用户数据或临时凭据带入仓库。

### 9.3 实现完成后的检查和交付

逐步用 `cargo test -p hanafubuki-agent-tui`、`cargo test -p hanafubuki-agent --lib user_shell`、`cargo test -p hanafubuki-agent-app-server --test two_agents` 以及对应设置、历史和协议测试覆盖改动的层。最后回到固定基线重新检查提交矩阵、命令清单和回归矩阵，逐项标明已对齐、项目约束下的差异、证据和剩余问题。修完遗漏后从仓库根目录运行完整检查。

```sh
cargo fmt --all --check
RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo xtask check
cargo test --workspace --all-features
```

若影响 SDK 消费的协议，按 `H/.github/workflows/ci.yml` 用所构建的二进制运行 TypeScript 与 Python SDK 检查和测试。同步更新 `H/site/content/docs/` 中 `terminal-interface`、`config-reference` 及实际涉及的 `configuration`、`app-server`、`architecture`、`internals`、`contributing` 中英文页面。说明忙中 Enter 和 Tab、显式命令与字面量、可撤回范围、断连与重启差异、设置和改键。正式文档更新后验证站点。

```sh
bun install --frozen-lockfile
bun run format:check:site
bun run site:check
bun run site:test
VITE_BASE_PATH=/hanafubuki-agent/ bun run site:build
```

核对两种语言每一页均已预渲染。报告实际通过、失败和未运行的检查，分开说明平台、模拟模型和真实进程覆盖。以上是后续实现的验收条件。本次仅提交分析和计划，待实现、实测和完整检查通过后再由收尾提交移除该临时文档。

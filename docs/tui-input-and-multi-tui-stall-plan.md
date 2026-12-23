# TUI 输入延迟、界面冻结与多 TUI 同步问题分析和修复计划

## 状态与范围

- 调查时间基准：commit `56aa48ee`
- 范围：`crates/tui` 的输入处理、事件循环、重绘调度，以及 `crates/app-server` / `crates/app-server-client` / `crates/agent` 的多 TUI 配置和界面状态同步
- 本文件是调查和修复交接文档；调查阶段没有修改生产代码
- 结论分三个层级：
  1. **已由代码静态证据确认**
  2. **符合用户现象、但仍需动态分析验证的候选根因**
  3. **已排除或已经修复的问题**

## 用户现象

1. 多个 TUI 同时运行，且运行时间较长后，输入第一个英文字母或数字时界面看起来冻结；输入第二个英文字母后恢复。
2. TUI 仍在实时刷新，能看到 Agent 持续工作，但此时键盘输入全部无响应；等待较久后输入才逐个响应。
3. 多个 TUI 同时存在同类问题。
4. 之前做过一轮修复，但问题没有完全消失。

## 一、已确认的代码事实

### 1. 输入读取线程本身没有发现旧的 stdin 预读问题

当前输入线程由 crossterm 负责读取：

- `crates/tui/src/tui/input.rs:150-168`
- `crates/tui/src/tui/input.rs:128-148`

当前代码中没有此前的 `ReplyPeek`、stdin 复制、逐字节预读和 cursor report 阻塞路径。历史修复 `563247b7` 已经移除了这些问题。

因此不能把当前首字符问题直接归因于已经删除的 `ReplyPeek`。

### 1.1 当前 first-char 状态机测试

现有测试已经明确了两项设计事实：

- ASCII 首字符 `RetainFirstChar` 超时后必须作为普通 `Typed` flush：
  `crates/tui/src/bottom_pane/paste_burst/tests.rs:5-18`
- 首字符可以由 `typing_preview` 绘制，但不会立即写入 textarea：
  `crates/tui/src/bottom_pane/chat_composer/paste_input/tests.rs:140-155`

因此修复目标不是取消暂存，而是保证首字符预览、burst deadline 和 frame 调度之间不产生不可见窗口。

### 2. 所有 app 事件共用一个无界 FIFO 队列

`TuiEvents` 使用无界 `std::sync::mpsc::channel()`：

- `crates/tui/src/interface/mod.rs:39-44`
- `crates/tui/src/interface/mod.rs:84-93`

同一个队列同时接收：

- 键盘、Paste、Mouse、Resize；
- Agent 事件；
- `StreamUpdate`、`InsertHistoryCell`、`LiveEntryCompleted`；
- `ScheduleFrame`；
- `SettingsChanged` / `InterfaceChanged`。

没有输入优先级、没有按事件类别分流，也没有合并队列中的重复事件。

### 3. 主循环一次只处理一个事件，流式事件可长期排在输入前面

`App::run` 的核心逻辑是：

- 计算 `next_frame` deadline；
- 调用一次 `events.recv_timeout(wait)`；
- 处理一个事件；
- 只有 `next_frame <= now` 时执行一次 `draw()`。

对应：

- `crates/tui/src/app/mod.rs:169-202`
- `crates/tui/src/app/mod.rs:208-234`

实时 Agent 输出持续产生事件时，键盘事件只能按 FIFO 顺序排队。`App::handle_event` 处理每个事件后还固定执行 `sync_second`、`sync_sidebar_parent`、`resume_queued_input`，这进一步放大每个事件的处理成本。

这与“界面持续刷新但键盘很久不响应”高度一致。

### 4. `ScheduleFrame` 没有事件级别的合并

`FrameRequester` 每次调用都会向 app channel 发送一个独立的 `AppEvent::ScheduleFrame`：

- `crates/tui/src/tui/mod.rs:318-337`

`App::schedule_frame` 虽然会用 `min` 计算更早 deadline：

- `crates/tui/src/app/mod.rs:576-582`

但它执行的是已经进入队列之后的事件处理，不能阻止多个 `ScheduleFrame` 事件本身进入无界 FIFO。

而大量路径会请求重绘：

- 键盘处理：`crates/tui/src/bottom_pane/mod.rs:235-272`
- `ChatWidget` 键盘处理：`crates/tui/src/chatwidget/mod.rs:373-443`
- streaming 更新：`crates/tui/src/chatwidget/streaming.rs:79-124`
- stream cell 插入：`crates/tui/src/app/message_consolidation.rs:32-63`
- 多个 UI 状态变化路径都有 `schedule_frame(Instant::now())`

因此一次操作可能产生多个 `ScheduleFrame`，持续流式输出还会不断向同一个 FIFO 注入 frame 请求。

### 5. 实时流式刷新会频繁更新 transcript 并请求绘制

Agent 流式输出通过：

- `crates/tui/src/chatwidget/streaming.rs:79-124`
- `crates/tui/src/app/message_consolidation.rs:32-63`

`apply_stream_update` 会：

1. 反向扫描 `transcript_cells` 查找 stream tail；
2. 插入 committed cell；
3. 更新 live tail；
4. 调用 `schedule_frame(Instant::now())`。

`CommitTick` 还会持续触发 `on_commit_tick`：

- `crates/tui/src/app/mod.rs:391-399`
- `crates/tui/src/streaming/chunking.rs:1-145`

这意味着实时工作状态下，app FIFO 可能同时堆积 Agent 事件、流式更新、commit tick、frame 请求和键盘事件。

### 6. 长 transcript 的每帧成本随时间增长

Scrollback 每帧调用 `tail.take`：

- `crates/tui/src/app/scrollback.rs:295-325`
- `crates/tui/src/app/scrollback.rs:169-215`

`measure_tail` 会遍历全部 tail cells：

- `crates/tui/src/transcript_view/tail.rs:35-55`

`render_tail` 还会从 tail 末尾反向扫描直到填满 viewport：

- `crates/tui/src/transcript_view/tail.rs:85-111`

`LayoutCache::get` 的缓存查找是线性遍历：

- `crates/tui/src/transcript_view/layout.rs:250-270`

缓存最多保留 64 entries / 8 MiB，并且淘汰时会重新统计字节数：

- `crates/tui/src/transcript_view/layout.rs:11-13`
- `crates/tui/src/transcript_view/layout.rs:297-309`

因此运行时间越长，`transcript_cells` 越多，每次 frame 的 tail 测量、layout lookup 和反向扫描成本都会上升。

### 7. 首字符会被 `PasteBurst` 暂存

普通 ASCII 字符进入 composer 后，调用 `PasteBurst::on_plain_char`：

- `crates/tui/src/bottom_pane/paste_burst.rs:222-254`
- `crates/tui/src/bottom_pane/chat_composer/paste_input.rs:188-210`

第一个普通 ASCII 字符返回 `CharDecision::RetainFirstChar`：

- `crates/tui/src/bottom_pane/paste_burst.rs:251-254`

`buffer_char` 会暂时不写入 textarea：

- `crates/tui/src/bottom_pane/chat_composer/paste_input.rs:216-220`

只有超时后才由 `flush_if_due` 返回 `FlushResult::Typed`：

- `crates/tui/src/bottom_pane/paste_burst.rs:295-330`

时间参数：

- `PASTE_BURST_CHAR_INTERVAL = 8ms`
- Unix active timeout = `8ms`
- Windows active timeout = `60ms`

见 `crates/tui/src/bottom_pane/paste_burst.rs:153-162`。

第二个快速字符会进入 `BeginBufferFromPending`，因此用户经常看到“第一键不动，第二键后恢复”的表象。

### 8. `App::draw` 在 paste burst 未完成时会跳过整帧

`App::draw` 开头执行：

- `self.chat_widget.handle_paste_burst_tick()`
- 如果返回 `true`，直接 `return Ok(())`。

对应：

- `crates/tui/src/app/mod.rs:584-591`
- `crates/tui/src/chatwidget/mod.rs:464-476`

这个路径的设计目的是避免渲染 paste 中不稳定的前缀，但它会导致当前帧被完全跳过。

需要区分两个相关但不同的问题：

1. first char 在 `typing_preview` 条件下可以显示：`crates/tui/src/bottom_pane/chat_composer/mod.rs:300-311` 和 `crates/tui/src/bottom_pane/chat_composer/render.rs:306-313`。
2. `App::draw` 的 burst tick 仍可能在 UI 层跳过整帧，从而放大首字符不可见或延迟。

现有测试证明首字符 preview 设计存在：

- `crates/tui/src/bottom_pane/chat_composer/paste_input/tests.rs:140-155`

但不能据此断言所有首字符冻结都完全由 paste burst 造成。

### 9. `settings.changed` / `interface.changed` 会在每个 TUI 上同步读取状态

服务端一次写入后广播：

- settings 写入：`crates/app-server/src/dispatch/settings.rs:45-58`
- settings action：`crates/app-server/src/dispatch/settings.rs:61-73`
- interface patch：`crates/app-server/src/dispatch/access.rs:101-109`
- TUI patch：`crates/app-server/src/dispatch/access.rs:112-121`

广播是空通知，不带 revision 或变化类型：

- `crates/app-server/src/dispatch/access.rs:68-90`

客户端映射到 app event：

- `crates/tui/src/agent_bridge/backend/remote/pump.rs:275-276`

每个 TUI 收到 `settings.changed` 后同步执行：

- `reload_server_preferences()`
- 读取 provider registry
- 读取 config warnings
- 如果 settings center 打开，刷新完整 catalog
- 请求一帧重绘

对应：

- `crates/tui/src/app/workspace/settings.rs:24-44`
- `crates/tui/src/app/preferences.rs:382-392`
- `crates/tui/src/app/workspace/settings.rs:34-43`

`reload_server_preferences` 还会再次读取并安装 interface state：

- `crates/tui/src/app/preferences.rs:388`
- `crates/tui/src/app/workspace/settings.rs:49-50`

这些读取通过同步 `block_on_backend` 完成：

- `crates/tui/src/agent_bridge/workspace.rs:325-337`
- `crates/tui/src/agent_bridge/settings.rs:172-195`

所以在某次同步 RPC 较慢或 Agent 锁被占用时，TUI 主线程会暂停处理键盘。

### 10. 多 TUI 是 O(N) 放大，不是无限广播风暴

每个 daemon 的 `Routes::broadcast_all` 只遍历本进程连接表中的每个 sender 一次：

- `crates/app-server/src/routes.rs:198-205`

没有跨 daemon 的广播图，也没有重试回写。

客户端 `app-server-client` 使用容量 256 的 tokio broadcast channel，lag 后丢弃旧事件并进入 catch-up，而不是无限排队：

- `crates/app-server-client/src/channel.rs:13-30`
- `crates/tui/src/agent_bridge/backend/remote/pump.rs:198-212`

因此：

- 不存在从 `settings.changed` 或 `interface.changed` 直接形成无限闭环的证据；
- 同一个 daemon 内的 N 个 TUI 确实会产生 N 倍读取、RPC、锁竞争和绘制工作；
- 这些工作是同步进入每个 TUI 主线程的，因此会形成多 TUI 同时卡顿。

### 11. 旧自反馈环已修复

旧的 `interface.changed` 自反馈问题已经在 `6bf63ea9` 中处理。

当前 `TuiState::install()` 会：

- 先保存服务端返回的 marks；
- 只把本地新增 usage 作为差集重新记录；
- 没有实际变化时通过 `sent == agents` 防止空 patch；

对应：

- `crates/tui/src/tui_state.rs:85-114`
- `crates/tui/src/tui_state.rs:140-180`

回归测试：

- `crates/tui/src/app/tests/agents.rs:564-580`

因此当前问题不是旧自反馈环复发。

---

## 二、根因分层判断

### A. 已确认的结构性根因

#### A1. 无界共享 FIFO 导致输入饥饿

输入、Agent 流式事件、`ScheduleFrame` 和配置通知共享同一条无界队列。实时工作时，输入没有优先级，主循环又逐条处理，因此键盘事件可能被大量流式更新和 frame 请求排在后面。

这是“实时刷新但键盘长时间不响应”的首要结构性根因。

#### A2. frame 请求没有去重和合并

`FrameRequester` 每次生成一个 `ScheduleFrame`。虽然 app 内的 `next_frame` 只能保留最早 deadline，但多个事件本身仍进入 FIFO，造成唤醒、循环和后续 `sync_*` 工作放大。

#### A3. 同步 settings/interface 刷新挂在 TUI 主线程

`settings.changed` 和 `interface.changed` 的每个客户端读取都在 app loop 上阻塞等待。N 个 TUI 时会出现 N 倍 RPC、文件读、锁和主线程等待。

#### A4. 长时间 transcript 的每帧成本是 O(N)

`measure_tail` 每帧扫描全部 tail cells，`render_tail` 反向扫描，`LayoutCache` 线性查找。运行时间越长、历史越大，draw 时间越长，进一步增加输入延迟。

### B. 最强的首字符冻结链

高置信度的静态因果链如下：

```text
ASCII 第一键
  -> PasteBurst::RetainFirstChar
  -> textarea 暂不写入
  -> ChatWidget 无条件 request_redraw
  -> 多个 ScheduleFrame 进入无界 FIFO
  -> App::draw 发现 burst tick 未到期
  -> handle_paste_burst_tick 返回 true
  -> 当前帧整体跳过
  -> 第二键或 8ms/60ms timeout 后进入 BeginBufferFromPending/Flush
  -> 后续帧才显示状态
```

对应代码：

- `crates/tui/src/bottom_pane/paste_burst.rs:153-162,222-254,295-330`
- `crates/tui/src/bottom_pane/chat_composer/paste_input.rs:188-220`
- `crates/tui/src/bottom_pane/mod.rs:265-272`
- `crates/tui/src/tui/mod.rs:318-337`
- `crates/tui/src/chatwidget/mod.rs:373-476`
- `crates/tui/src/app/mod.rs:169-202,576-591`

这里需要保留边界：

- `typing_preview` 可以在条件满足时显示首字符；
- 因此不能声称所有首字符都必然完全不可见；
- 这条链是“首字符延迟/跳帧”的高置信度解释，不应替代对真实终端和长 transcript 的动态 profiling；
- 没有证据表明存在死锁或永久丢键。

### C. 多 TUI 同步根因

当前没有无限广播风暴。更准确的描述是：

> 单次变更触发服务端一次广播；同一 daemon 的每个 TUI 都同步重新读取多份状态，导致 O(N) 的 RPC、`tui-state.json` 整文件读取、锁竞争、配置读取和重绘请求。

如果多个 TUI 同时存在：

- `settings.changed` 路径可能让每个 TUI 读 preferences、interface state、provider registry、config warnings；
- `interface.changed` 路径会让每个 TUI 读 `tui-state.json`；
- settings center 打开时，每个 TUI 还可能重建 settings catalog；
- 配置和 interface state 的锁会让多个 daemon/连接进一步串行化。

这解释了“多个 TUI 同时存在同样问题”。

### D. 仍需动态验证的内容

以下不是静态代码不能证明，而是需要用 profiling/压测确认其主导程度：

1. 实际最慢环节是 `measure_tail`、Markdown/layout、`Tui::draw`、还是同步 RPC；
2. 首字符冻结在目标终端、tmux/SSH、Windows ConPTY 下是否主要来自 paste burst 还是长历史 draw；
3. 多 TUI 同 daemon 同时触发时，`interface_storage.gate`、`config.toml.lock` 和 app event FIFO 各自占用的时间比例；
4. 共享 terminal 下的 crossterm 全局 event reader 是否存在额外的跨进程输入竞争。

---

## 三、修复原则

1. **保留 `PasteBurst` 的 paste 检测语义**，不要用关闭 `disablePasteBurst` 作为修复。
2. **输入必须优先于普通流式渲染工作**。
3. **frame 请求只保留一个有效 deadline**，不在 FIFO 中积累重复 `ScheduleFrame`。
4. **配置和状态同步不能在 TUI 主线程同步阻塞**；主线程只接收已经合并后的结果或事件。
5. **服务端广播增加 revision/版本**，客户端按 revision 去重，避免 N 个连接每次空通知都完整重读。
6. **长期 transcript 做增量测量和布局缓存复用**，不要通过降低功能正确性来避开布局。
7. **不增加任意全局 timeout 或固定事件数量上限来掩盖问题**。事件预算可以限定单轮处理的并发/工作量，但不能让累计任务因此被拒绝或截断。

---

## 四、分批实施计划

### Phase 0：可观测性基线和回归测试

先不改行为，增加或记录以下指标：

- app event queue 深度，至少区分 input / agent / schedule；
- 每个 frame 的 `draw` 耗时；
- `measure_tail` 的 tail cells 数量和耗时；
- `LayoutCache` 命中率、lookup 次数、淘汰次数；
- 每个 `settings.changed` 的客户端读取耗时；
- `interface_state()` 锁等待和文件加载耗时；
- paste burst 首字符从输入到画面出现的延迟。

测试先行：

- 连续输入单字符，不输入第二字符；
- 流式输出期间输入 key；
- 长 transcript 下 frame 和输入延迟；
- 多 TUI 同时收到 settings change 时的读取次数；
- `interface.changed` 重复通知不产生自 patch。

### Phase 1：修事件循环和 frame 调度（P0）

目标：先解决“实时刷新时输入排队”和多个 `ScheduleFrame` 放大。

#### 1. 合并 `FrameRequester`

涉及：

- `crates/tui/src/tui/mod.rs:318-337`
- `crates/tui/src/app/mod.rs:576-582`

建议实现：

- `FrameRequester` 持有共享 pending deadline；
- `schedule_frame` / `schedule_frame_in` 只把 pending deadline 更新为更早值；
- 只有从无到有创建 pending deadline 时才向 app 队列发送一个 `AppEvent::ScheduleFrame`；
- app 处理 `ScheduleFrame(at)` 后清空 pending，并处理下一次 `draw`；
- 保留 `MIN_FRAME_INTERVAL`。

验收：

- 连续 100 次 `schedule_frame` 不会向 FIFO 塞入 100 个 `ScheduleFrame`；
- burst tick、stream update、输入触发的 frame 都能合并；
- 任何一次有效 frame deadline 都不会丢失。

#### 2. 输入队列优先

涉及：

- `crates/tui/src/interface/mod.rs:39-93`
- `crates/tui/src/app_event.rs:32-90`
- `crates/tui/src/app/mod.rs:169-202`

建议将 app event channel 拆为：

- `input`：Key / Paste / Mouse / Resize；
- `normal`：Agent / stream / reply / settings；
- 或保持一个公共 channel 但增加高优先输入队列。

主循环规则：

- 每轮先 drain 输入队列；
- 优先处理审批、问题、中断等控制事件；
- 每个时间片限制普通流式事件处理量，但剩余事件保持在队列等待下一次；
- 不要因为普通事件多就直接跳过输入。

验收：

- 高吞吐 `StreamUpdate` 注入时，key event 不会等待完整 stream backlog；
- Esc/Ctrl+C/Interrupt 仍保持高优先级；
- Paste、Mouse、Resize 不丢事件；
- 不引入输入被取消的语义变化。

#### 3. 流式更新合并

涉及：

- `crates/tui/src/chatwidget/streaming.rs:79-124`
- `crates/tui/src/app/message_consolidation.rs:32-63`
- `crates/tui/src/app_event.rs:32-90`

建议：

- 同一 session、同一 stream 的连续 `StreamUpdate` 只保留最新 tail；
- committed cells 保持顺序不可合并；
- `shown` 只保留最新 `TailRows`；
- `CommitTick` 只保留一个待处理 deadline，不在 FIFO 堆多个相同 tick；
- 处理 stream 时扫描 `transcript_cells` 改成 maintenance/pointer index，至少不要每个 chunk 反向 O(N) 扫描。

### Phase 2：修 paste burst 与首字符渲染（P0）

涉及：

- `crates/tui/src/bottom_pane/paste_burst.rs`
- `crates/tui/src/bottom_pane/chat_composer/paste_input.rs`
- `crates/tui/src/bottom_pane/mod.rs:235-272`
- `crates/tui/src/chatwidget/mod.rs:373-476`
- `crates/tui/src/app/mod.rs:584-591`

目标：保留 paste 检测，但不让首字符造成整帧冻结。

#### 1. 仅在真实状态变化时请求 immediate redraw

检查 `ChatWidget::handle_key_event_at` 当前最后无条件：

- `self.request_redraw()`

改为由 composer/bottom pane 返回明确的 redraw 结果，至少区分：

- textarea/command/popup/selection 真变化；
- `RetainFirstChar` 仅暂存；
- paste burst active 但可见内容未变化；
- 需要 burst deadline。

#### 2. burst tick 不跳过整个 App frame

当前：

- `handle_paste_burst_tick()` 返回 `true` 时 `App::draw` 直接跳过。

建议拆成：

- `on_paste_burst_deadline(now)` 负责状态机和 flush；
- 是否绘制 composer 的 transient preview 由显示状态决定；
- modal/settings/approval/search 等非 composer 内容不应因为 paste burst 跳过；
- `typing_preview()` 可显示时，确保 frame 能绘制首字符；
- paste 中间态仍可抑制不稳定 prefix，但不能跳过无关窗口。

#### 3. 明确 8ms/60ms 语义

保留：

- Unix `PASTE_BURST_CHAR_INTERVAL = 8ms`；
- Windows active timeout `60ms`；
- `recommended_flush_delay = 8ms + 1ms`。

不要通过把所有 timeout 改成 0 来规避问题；应验证 timeout 到期时一定有一个有效 frame deadline。

### Phase 3：多 TUI 设置和 interface state 同步（P1）

涉及：

- `crates/app-server/src/dispatch/access.rs:68-121`
- `crates/app-server/src/routes.rs:198-205`
- `crates/app-server-client/src/event.rs`
- `crates/app-server-client/src/connection/mod.rs`
- `crates/tui/src/app/workspace/settings.rs:24-51`
- `crates/tui/src/app/preferences.rs:382-392`
- `crates/agent/src/service/interface_state.rs:239-293`

#### 1. settings.changed 和 interface.changed 增加 revision

服务端至少提供：

- settings revision；
- interface state revision；
- 可选变化类别（不是必须）。

广播 payload 目前是空对象，可以改成带 revision，例如：

```json
{
  "revision": 42
}
```

客户端缓存已处理 revision；相同 revision 直接忽略；连续的 settings/interface 通知只读取最后一次 revision。

验收：

- N 个 TUI 收到同一 revision 时，每个 TUI 最多执行一次合并读取；
- revision 递增时不会漏最终状态；
- 不要求新客户端兼容旧 daemon 的永久兼容层；若需要旧协议，按项目现有兼容原则处理。

#### 2. `settings.changed` 不再连带读 interface state

目前：

- `reload_server_preferences()` 末尾执行 `read_interface_state()`：
  `crates/tui/src/app/preferences.rs:388`

改为：

- preferences 更新只读 preferences / provider / warnings；
- interface state 只响应 `interface.changed`；
- 如果某个 settings key 确实改变 interface state，由服务端在写入时单独发 `interface.changed`。

#### 3. settings center refresh 改为 dirty/coalescing

当前 `SettingsCenter::refresh()` 只在无 pending 时发起完整 catalog read：

- `crates/tui/src/settings_center/mod.rs:216-221`

建议增加：

- `refresh_pending` / `refresh_dirty`；
- pending 期间只标 dirty；
- 当前请求返回后，如果 dirty，只发起一次 `CatalogCall::Read`；
- 设置中心关闭时，不构建整个 catalog。

#### 4. interface state 内存快照和跨进程写保护

当前每次：

- `interface_state()` 都在 `interface_storage.gate` 下调 `StateFile::load`：
  `crates/agent/src/service/interface_state.rs:251-261`
- `patch_interface_state()` 在锁内 load → merge → atomic save：
  `crates/agent/src/service/interface_state.rs:263-293`

建议：

- Agent 内缓存最新 `AgentInterfaceState` 和 revision；
- 读返回内存 snapshot；
- 写在同一锁内更新并持久化；
- 跨进程共享 data dir 时增加必要的文件级 write lock，避免多个 daemon 的 lost update；
- 增加一个测试确认多个 patch 不会丢失 pinned/hidden/usage。

### Phase 4：长 transcript 和 draw 路径优化（P1）

涉及：

- `crates/tui/src/transcript_view/tail.rs:35-111`
- `crates/tui/src/transcript_view/layout.rs:11-13,250-309`
- `crates/tui/src/app/scrollback.rs:295-374`

#### 1. `measure_tail` 缓存

缓存 key 至少包括：

- cell identity/pointer；
- cell revision；
- width；
- presentation；
- theme revision。

只在变化时重新测量，不能仅靠每帧递增 frame counter 强制全部重新 layout。

#### 2. `render_tail` 复用 `TailEntry`

`measure_tail` 已经得到每个 entry 的 rows；

`render_tail` 直接用这个结果定位可见窗口，避免再次从末尾对每个 cell 调 `current_layout`。

#### 3. `LayoutCache` 查找结构化

当前线性 `entries.iter().position`：

- 用更强的 key（例如 pointer identity + variant）或退化缓存；
- 保留 revision/width/presentation/theme/animation 失效规则；
- 淘汰时维护 bytes 计数，避免每帧重新 sum。

### Phase 5：持续压测和动态验证

在 Phase 1-4 后运行：

1. 单 TUI、长时间 transcript，构造大量历史 cells；
2. 流式输出持续时注入键盘事件；
3. 连续输入 ASCII 首键但不发第二键；
4. 运行 N 个 TUI 指向同一个 daemon；
5. 连续写入 settings 和 interface state；
6. Windows ConPTY 与 Unix 终端分别测试；
7. 记录 frame duration、input latency、queue depth、RPC latency 和 cache hit rate。

---

## 五、测试矩阵

### 输入与 paste burst

- [ ] 单 ASCII 字符：`RetainFirstChar` 后超时 flush 为 `Typed`
- [ ] 两个 ASCII 字符：进入 `BeginBufferFromPending`，最终作为 paste/连续输入处理
- [ ] 非字符、Esc、Paste、IME、Vim 路径仍能 flush pending
- [ ] `typing_preview` 条件下首字符在首帧可见
- [ ] burst pending 时 modal/settings/approval 帧不被整帧跳过
- [ ] 连续输入不产生多个 `ScheduleFrame`

### 事件循环

- [ ] Agent 高吞吐流式事件期间 key 延迟有界
- [ ] 输入优先于普通 stream update
- [ ] `CommitTick` 不重复堆积
- [ ] stream update 可合并但 committed cell 顺序不丢
- [ ] 审批、问题、Esc/Ctrl+C 不被 stream backlog 延迟

### 多 TUI

- [ ] N 个 TUI 收到同一 settings revision 时只执行一次有效刷新
- [ ] `settings.changed` 不重复读取 interface state
- [ ] settings center 关闭时不构建 catalog
- [ ] settings center 打开时连续通知合并成一次最终刷新
- [ ] `interface.changed` 重复安装不产生额外 patch
- [ ] 多 daemon/多进程同时 patch `tui-state.json` 不丢更新

### 长时间 transcript

- [ ] tail cell 数增长时输入响应不线性恶化
- [ ] `measure_tail` 命中缓存时没有重复 layout
- [ ] 修改单 cell revision 只重新布局该 cell
- [ ] width/theme/presentation 变化会正确失效缓存
- [ ] 滚动、展开、折叠、搜索和 selection 与现有 snapshot 一致

### 回归测试

- [ ] `cargo test -p hanafubuki-agent-tui --all-features --lib`
- [ ] 新增流式输入压力测试
- [ ] 新增多 TUI revision/合并测试
- [ ] 既有 `crates/tui/src/app/tests/agents.rs` self-feedback 测试保持通过
- [ ] 长 transcript snapshot / layout 测试保持通过

---

## 六、实施顺序和依赖

推荐顺序：

1. **Phase 1：事件循环和 `ScheduleFrame` 合并**
   - 最先做，因为它直接影响所有输入和刷新路径。
   - 先加入 queue 深度和 frame latency instrumentation，避免后续修复靠感觉判断。

2. **Phase 2：paste burst 首字符修复**
   - 依赖 Phase 1 的 frame 合并，否则只改 `request_redraw` 仍可能被大量流式 frame 请求排队。
   - 保留 paste burst 状态机和现有测试语义。

3. **Phase 3：多 TUI revision、合并和异步 state 读取**
   - 解决 N 个 TUI 的 O(N) 同步读取。
   - 需要同时改服务端协议、app-server-client event 类型和 TUI handler。

4. **Phase 4：transcript tail 缓存和长期运行优化**
   - 解决长时间运行后的渐进式退化。
   - 需要保留现有 transcript snapshot、搜索、selection 和 disclosure 行为。

5. **Phase 5：端到端压测和 Windows/Unix 双平台验证**

---

## 七、明确排除的旧问题与无需重复修复的路径

### 已排除：当前 stdin `ReplyPeek` 问题

- 当前 `crates/tui/src/tui/input.rs:150-168` 已经直接使用 crossterm event parser。
- `ReplyPeek`、stdin 复制、逐字节 peek 和 cursor report 阻塞已在 `563247b7` 移除。
- 不应在本修复中重新引入字节级 stdin peeking。

### 已排除：旧 `interface.changed` 无限自反馈

- `TuiState::install()` 已做 server usage 差集：
  - `crates/tui/src/tui_state.rs:85-114`
- `TuiState::queue()` 在 `sent == agents` 时不发送空 patch：
  - `crates/tui/src/tui_state.rs:140-153`
- 回归测试：
  - `crates/tui/src/app/tests/agents.rs:564-580`

### 已排除：无限跨 daemon 广播图

- `AppServer::Routes` 的 `broadcast_all` 只遍历一个 daemon 的 connections：
  - `crates/app-server/src/routes.rs:198-205`
- 没有证据表明各 daemon 会把 `settings.changed` 或 `interface.changed` 再次广播给其他 daemon。

---

## 八、交接约束

- 优先使用现有项目结构和小型 helper；不需要为了修输入延迟重写整个 TUI。
- 生产代码不放内联测试；新增回归测试放在现有 `tests` 目录中。
- 保留模块规模限制：生产文件 600 code lines、测试文件 900、生产函数 200。
- 不通过 `#[ignore]`、提高测试 timeout、降低测试并发或缓存失败来掩盖问题。
- 多 TUI 协议变化后，同时更新 EN/ZH 站点文档中涉及：
  - `settings.changed`
  - `interface.changed`
  - shared sessions / settings sync
  - TUI paste burst 行为
- 本计划是临时工作文档，修复完成后按仓库规则删除或迁移到正式文档。


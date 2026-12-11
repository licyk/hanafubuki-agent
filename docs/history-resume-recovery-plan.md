# 历史会话恢复故障分析与修复计划

基线为 `b5939250`。2026-12-11 在 Linux 本机复现。本轮交付诊断和实施计划。验收对象是用户从终端打开旧会话、看到完整对话并能继续工作这一整条路径。

## 故障分布

本机默认数据目录的历史索引与 rollout 文件按会话 ID 对得上，共 **132 条**，其中活动目录 98 条、归档目录 34 条，39 条带 fork 谱系。对同一份历史做两次端到端 RPC 读测，两次客户端均使用当前 Rust 生产类型解码。

| 服务端 → 当前读取端 | 会话数 | 恢复并读完全部分页 | 首页 Assistant 字符串解码失败 | 首页缺少 messageId | 进入分页前恢复失败 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 本机已安装 0.20.0，活动目录 | 98 | 19 | 71 | 3 | 5 |
| 本机已安装 0.20.0，归档目录 | 34 | 4 | 28 | 1 | 1 |
| 工作树服务端，活动目录 | 98 | 93 | 0 | 0 | 5 |
| 工作树服务端，归档目录 | 34 | 33 | 0 | 0 | 1 |

**103 条由展示协议不兼容触发，另有 6 条由核心的恢复校验触发。** 两次在 `session/resume` 失败的是同样的六条。就这份快照，目前没有任何一条有足够证据归类为真正损坏。仅升级 daemon 能消除本次观察到的跨版本展示差异，六条核心拒绝仍须修复。

### 实测方法与边界

- 在原环境只读盘点文件、SQLite 及默认 daemon 的握手信息。运行中的默认 daemon 与已安装 CLI 对应同一个可执行文件 inode，握手报告协议 2、版本 0.20.0。工作树客户端也报 0.20.0。用户给出的三段 Assistant 正文分别命中三个不同的真实会话。没有在运行中的用户连接上调用会接管会话的 `session/resume`。
- 使用 SQLite 在线备份固定索引快照，复制 active、archived、attachments。按投影记录的字节边界逐个核对全部 132 个 JSONL 前缀的 SHA-256。取样时源文件没有超出这些边界的尾部，共 8,576,177,745 字节 rollout。分别给两套真实服务端独立的私有副本，在副本 SQLite 中把 `agent_sessions`、`agent_projection_repairs` 的绝对 rollout 路径重定位到各自副本。没有复制用户凭据、调用真实模型、改写原库或重启用户 daemon。
- 按 ID 逐一执行 `initialize → session/resume → session/snapshot → history/presented-page`。使用默认的 200 个历史项、降序、首页不指定 revision，后续固定首页的 `throughRevision` 并跟随 `olderCursor` 到空。另起一个链接当前 `client-types` 的探针，使用生产路径相同的 `serde_json::from_value::<AgentPresentedPage>` 逐页解码。探针在一页解码失败后仍从原始响应信封取 cursor，从而能统计后续坏页。真正的 TUI 会在错误处停止。
- 两套服务端分别返回 1,144 页，49 条会话超过一页，最大 129 页。已安装服务端的 **1,116 页**首先报 Assistant 字符串错误、**4 页**首先报缺少 `messageId`、**24 页**可解码。工作树服务端的 **1,144 页全部可解码**。展示条目数分别为 126,753 与 128,114，新格式可多投影时间等展示事件。继承的父前缀会随子会话分页出现；这些计数不等于唯一磁盘消息数。
- 用生产 TUI 和隔离 WebSocket 服务端实际打开上述三个真实会话的副本，均复现 Assistant 形状错误；另选一个首页首先遇到旧完成标记的真实会话，复现缺少 `messageId`。全量 132 的结果来自恢复 RPC 与 Rust 解码器，这四个样本另外经过终端渲染入口。
- 再用本地固定应答的模型服务生成全新会话。当前 TUI 正常收到实时回答，执行 `/exit`，在新进程按 ID 恢复。已安装服务端配已安装 TUI、工作树服务端配工作树 TUI 均显示原回答；两种交叉组合均报 `invalid history/presented-page result`。这是实际终端新建、退出、重开的结果，独立于老历史的写入年代。

## 原因一：回放协议变了，握手仍然成功

TUI 的 `open_with_snapshot` 先让服务端接管会话，再取运行时快照和展示页。服务端读取带来源身份的规范历史，随后将其投影为供人阅读的条目。客户端收到成功的 JSON-RPC 响应后，在通用 `request` 中一次性反序列化整页。一个元素形状不匹配，错误就以 `invalid history/presented-page result` 返回，后续的来源 ID 映射、画面构建和旧页加载都没有机会处理它。[恢复入口](../crates/tui/src/agent_bridge/commands.rs) · [远端分页](../crates/tui/src/agent_bridge/backend/presentation.rs) · [服务端分派](../crates/app-server/src/dispatch/sessions.rs) · [历史投影](../crates/agent/src/service/presentation.rs) · [客户端解码](../crates/app-server-client/src/service/mod.rs)

| 条目 | 已安装版本的实际呈现 | 当前工作树呈现 | 影响 |
| --- | --- | --- | --- |
| `assistant` | `{"type":"assistant","value":"示例回答"}` | `value` 是带 `text`、`turn`、`messageId`、`phase` 的对象 | 给对象字段加默认值，仍读不了旧字符串。 |
| `finalAnswer` | `value` 只有 `source`、`turn` | 另外要求 `messageId` | 对话正文之前可能先出现此标记，此时首页先报缺字段。 |
| `turnTiming` | 该代服务端不发送 | 新增计时事件 | 旧客户端遇到新标签或新 Assistant 对象，也可能拒绝整页。 |

`3bad2cdb` 引入了无消息 ID 的完成标记；已发布的 `v0.20.0` 源码保留字符串 Assistant。`61ebef14` 改变 Assistant 形状，扩充完成标记并加入计时。`ca25c55b` 为工具增加了可选的 `group`；该字段有默认值，和本次两种报错无直接关系。在固定快照的 SQLite 投影中，15,493 条规范 `assistant_message` 的 `content` **均已有 `messageId`**。给历史文件批量补 ID 无法改变旧服务端发出的展示 JSON。[展示类型](../crates/client-types/src/transcript.rs) · [规范消息类型](../crates/session-types/src/model/conversation_item.rs)

daemon 的复用检查核对实例与协议等信息；两个不同构建继续使用协议 2，包版本也相同。实时回答走事件流，恢复走展示分页，因此刚刚成功显示的回答也可能在重开时失败。用提交时间、可执行文件路径或版本号猜测展示格式，在远程连接时尤其不可靠。[daemon 复用](../crates/cli/src/daemon.rs) · [客户端握手](../crates/app-server-client/src/connection.rs) · [协议兼容约定](../site/content/docs/app-server.en.mdx#stability)

## 原因二：独立 shell 回合合法完成，却被要求有模型回答

两个服务端都拒绝了四条活动会话。它们最后一个回合的运行时状态都是 completed，`finalAnswerMessageId` 为空；规范投影中对应回合都只有一个 `turn_start` 和一个 `user_shell_command`。整个快照恰有这四个 shell 项。

写入路径允许未采样模型的独立 `!command` 用空 answer 完成，命令的结果提交在自己的 shell 历史项中。恢复的 `validate_persisted_message_state` 却对 `(Completed, None)` 无条件报错。错误发生在 `session/resume` 内，外层再包装成 “no session … to resume”，容易被当成会话不存在。[shell 写入](../crates/kernel/src/service/tool_execution/user_shell.rs) · [完成回合](../crates/kernel/src/service/turn/terminal.rs) · [持久化校验](../crates/kernel/src/service/validation/persistence.rs) · [激活已保存会话](../crates/agent/src/service/history.rs)

## 原因三：继承的压缩检查点被放进了子会话的 revision 空间

余下两条分别是活动与归档的侧会话。创建 fork 时复制源会话的 `model_context_boundary` 和窗口，子会话的 revision 独立计数。恢复检查却要求 `checkpoint.snapshot.source_revision <= 子会话当前 revision`。实际的两组数值分别为 **3 > 1**、**38,122 > 622**。

两条记录均有谱系基点。沿各自 `historyBase` 的 ordinal 与字节边界读取父 rollout，末端恰好落在声明的字节偏移，父记录的 `modelContextBoundary` 与子会话继承的值完整相同。检查点都是 completed，窗口身份和链尾匹配，有初始上下文摘要，替换项未越过边界。证据指向跨会话比较 revision；把这两条丢进隔离区会损失本来可恢复的工作。[fork 创建](../crates/kernel/src/service/session/fork.rs) · [谱系边界](../crates/history/src/store/query/lineage.rs) · [恢复入口](../crates/kernel/src/service/recovery/helpers.rs) · [窗口与检查点校验](../crates/kernel/src/service/validation/history.rs)

## 实施顺序

每阶段独立提交。依赖方向保持为服务端拥有规范历史和权限，客户端负责呈现，嵌入方继续取得类型化数据。

1. **固定失败边界。** 用自造文本固化已发布版本及当前版本的真实响应形状，在客户端的实际请求解码入口和双端 app-server 测试中分别触发字符串、缺 ID、反向混用、未知新标签和后续页失败。另用正常写入 API 创建独立 shell 回合、压缩后 fork 的侧会话，销毁实例再恢复，先复现两个 kernel 失败。现有同构建的往返和工具分页测试继续保留。[跨进程测试](../crates/agent/tests/cross_process_types.rs) · [双端分页测试](../crates/app-server/tests/two_agents/sessions.rs) · [恢复契约测试](../crates/kernel/tests/persistence_contract)
2. **在展示响应边界兼容既有数据。** 给远程展示页设专用读取入口，信封中的页边界、revision 仍按协议验证。已知条目走类型化解码；显式支持字符串 Assistant、富对象 Assistant、有／无 ID 的完成标记。把缺失的回合关联建模为“无关联”：正文仍渲染，只有可信身份齐全时才归组和折叠。无 ID 的完成标记不能吞掉相邻回复、误折叠最终答案或连到下一页的另一个回合。禁止伪造消息 ID（包括零、数组下标和正文哈希）。未来标签可显示一条可辨识的占位；已知但不可读的展示项反馈页中位置和类型，继续显示同页其他项，保留 cursor。结构损坏到无法确定分页边界时返回可诊断的页错误，不能假装读到了结尾。该读取器只作用于展示响应，model context、批准状态和历史原文继续走原契约。[回放渲染](../crates/tui/src/chatwidget/replay.rs) · [回合折叠状态](../crates/tui/src/history_cell/turn_tools.rs)
3. **让服务端按协商生产展示，不惊动正在工作的 daemon。** 建议在 initialize 结果增加可选展示格式能力，同一个 `history/presented-page` 方法使用专用请求类型。新客户端只有收到肯定能力才填富格式选择字段；旧服务端继续收到原请求，第二步的读取器可读回旧字符串或过渡构建的富对象。新服务端在未指定格式时输出已发布 0.20.0 能读的形状，省略计时等旧端未知的事件；显式选择富格式时保留消息身份、计时、工具分组与现有视觉行为。在应用投影完成后适配 wire 形状，两个 writer 共享同一历史查询。当前的 `AgentTranscriptPageRequest` 还被其他方法使用且拒绝未知字段，新增选择应限于展示 RPC，同步严格请求清单和正式协议文档。两条格式共用当前连接的会话所有权和分页校验。测试新旧组合、缺能力、重连、socket／WebSocket 与 stdio。两个未升级的开发构建可能发出完全相同的请求却期待不同格式；没有协商信息时承诺已发布格式，向过渡构建用户说明需要更新客户端。修复不自动停止、重启或接管其他用户的任务。[握手类型](../crates/app-server-protocol/src/payload.rs) · [分页请求](../crates/session-types/src/conversation.rs) · [严格请求清单](../architecture/strict-decoding-policy.toml)
4. **对齐 shell 的写入与恢复规则。** 在持久化恢复边界按同一会话、同一回合的规范 shell 项判定合法的独立 shell 完成态。优先复用现有回合来源、独立命令身份和按回合读历史的接口；只有当前模型上下文不足以判定时，才回查固定 revision 的规范历史。回合内辅助 shell、别的回合的 shell 项不能为缺失的模型回答背书。保持对已有最终回答引用、重复 ID、非 completed 回合错误引用的校验。真实测试成功及非零退出 shell、重启、继续下一次普通模型回合；恢复时不得重新执行命令。模型回合丢失应有的最终引用要保留独立负例。
5. **按来源验证 fork 的压缩边界。** 自身产生的检查点继续用自身 revision 约束。遇到可能继承的旧检查点，通过已验证的 `historyBase` 在既有谱系读取端取得固定父前缀的边界证据，再决定比较所用的 revision 空间。父会话可能继续工作，不能取父会话最新状态；父本身也可能继承祖先的检查点。若后来子会话自行压缩，切回子会话验证。优先利用既有基点，无须给所有旧记录补写来源字段。保留窗口身份、链连续性、摘要、替换项边界及父前缀完整性检查。覆盖多代 fork、父归档、子首次压缩和错误谱系／被篡改检查点的拒绝路径。避免在普通分页或每个回放项上重复扫描父 rollout。
6. **错误分层与用户操作。** 将“ID 不存在”、授权失败、已找到但无法激活、展示降级和传输失败分别传回调用者；保留原始错误分类，避免靠字符串推测故障层。Rust 解码错误可能包含整段助手文字，界面与诊断给出阶段、条目位置、类型和必要的版本信息即可。已有会话切换失败时保留原界面可操作，旧页失败允许重试；不以隔离、重建索引或清空会话来处理显示问题。将握手降级、恢复不重放命令、排查与非破坏性恢复方法同步到中英文正式文档。

## 最终验收：逐个恢复本机实际已有的历史对话

1. **冻结可核销的分母。** 在用户本机重新枚举 active、archived、索引、已有隔离记录及谱系。以本次 98 + 34 为基线；若期间有增删或归档，按 ID 对账并单列变化，纳入新增会话。为每种构建和写入场景建立独立私有副本。用 SQLite 在线备份及已提交 rollout 边界校验处理并发追加；若发现投影落后，保留尾部并在副本用正式恢复流程重建、对账，不能截掉用户新增历史来取得通过。重定位副本索引里的绝对路径并核对附件，禁止把测试写回原目录。仓库和 CI 只放合成 fixture；真实内容、索引、令牌和截图留在本机。
2. **全量通过生产恢复入口。** 用修复后的服务端和客户端，对每个实际 ID 执行接管、读取快照、展示首页、固定 revision 遍历全部旧页至无 cursor；确认没有重复 cursor、静默截断、丢正文或重复显示。另用生产 TUI 的伪终端驱动逐个打开这批会话（可从 `resume <id>` 精确指定），观察成功打开会话、首屏进入可交互状态、旧页可加载、退出后再次打开。空会话按已打开的正确身份验证。至少在交互式 `/resume` 选择器覆盖活动、归档、主／侧会话以及用户报告的三个样本；通过归档浏览路径检查状态，只有需要试写时才在单独的副本上显式还原。按会话记录各阶段结果、页数和降级项数，区分 Rust RPC 成功与 TUI 真正打开。**本次 132 条均以能够恢复为预期，包括上述四个 shell、两个 fork。**
3. **核对内容与可继续性。** 按规范历史和侧会话截断规则核对助手正文、工具结果与详情、图片引用、计划、思考及最终回答；可在本地用摘要比对，按类型区分纯显示元数据。正文跨页、fork 共享前缀、最终回答与完成标记跨页均需有断言。对上述六条和用户报错样本，在一次性可写副本追加受控模型回合、正常退出、再次恢复，核对新增回合只出现一次，原历史前缀不变，shell 没有被重跑。用受控模型另建全新会话，再走实际 TUI 的“发送 → 收到回答 → 退出 → 恢复”；覆盖评论后总结、仅最终回答和独立 shell。
4. **执行版本矩阵。** 补丁客户端对已安装旧服务端，在本次基线中已能激活的 126 条应能正确展示、翻页；旧服务端自身拒绝的六条须提示服务端恢复失败，不计为客户端修复成功。已发布旧 TUI 对新服务端可读经典格式；新 TUI 对新服务端可用完整富格式；另测新客户端读取未协商却返回富对象的过渡构建。各取真实示例，以 socket 或 WebSocket 断开并重连，验证会话仍可继续、没有新发模型回合或擅自重启 daemon。
5. **严格定义损坏例外与发布门槛。** 每个未恢复 ID 都须给出失败阶段、私有副本重现方式、具体不变量，以及独立于展示解码器的文件或引用损坏证据。验证可从规范 rollout 重建的索引不能算损坏；缺资源、权限错误、版本差、超时或没有核查的记录单列为未完成。另用合成损坏样本证明拒绝／隔离保存原件，其他会话仍可用。最后报告“总数、完整恢复、仅可读、真正损坏、未完成”及实际平台。运行仓库规定的 fmt、全目标全特性 check 与 Clippy、`cargo xtask check`、全量 Rust 测试；验证涉及的 SDK、双语文档与文档站。所有可恢复的实际会话和自动化回归通过后再移除这份临时计划。

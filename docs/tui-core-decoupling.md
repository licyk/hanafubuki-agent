# TUI 与核心解耦：源码分析与实施计划

状态为实施中。分析基线为 hanafubuki-agent `d277a005f1fc` 和同级工作树 `../codex` 的 `e03a04055117`。下文的“已有”指代码中存在的路径；双机、断线与平台场景列在验收部分，尚未据此做实机验证。

## 交付边界与用户体验

保留现有 Rust 嵌入 facade。交互式 CLI 的默认入口先连接本机 daemon，必要时启动独立进程；指定远程端点则直接连接服务器，客户端不需要 Provider、MCP 配置、工作区或本地 Agent。两种入口使用同一个 TUI、客户端和应用协议。服务器可以独立启动，供 TUI、SDK 或其他宿主驱动。可用功能由所连服务器的版本、平台、权限和已启用插件决定。

例如，在笔记本上连接构建机，打开模型菜单应看到构建机的 Provider，选定模型后下一次推理由构建机用自己的凭据发起。在设置中心新增 MCP 后，构建机启动 MCP 进程或连接 MCP 端点。输入 `!pwd`、使用 `@文件`、查看 diff、导出到相对路径，均以构建机上的会话工作区为准。关闭笔记本后，已受理的任务继续运行；重新连接原服务器可以找到原会话、跟进输出、回答待处理请求或中断原 turn。

## Codex 的实现和可借鉴的部分

以下路径相对于参考工作树的 `codex-rs/`。

| 要回答的问题 | 源码入口 | 观察与取舍 |
| --- | --- | --- |
| 谁决定运行几个进程？ | `tui/src/lib.rs` 的 `AppServerTarget` 和目标选择，`tui/src/daemon_startup.rs`，`tui/src/app_server_connection.rs`，`app-server-daemon/src/launch.rs` | 实际有 Embedded、LocalDaemon、Remote、Cloud。显式指定端点与隐式发现 daemon 的失败策略不同，部分隐式本地场景允许退回 Embedded。借鉴发现、兼容性与启动就绪检查。本项目交互默认要求双进程，连接失败应给出对应端点的错误，避免在另一份配置上开始工作。 |
| TUI 怎样调用核心？ | `tui/src/app_server_session.rs` 的 `AppServerSession`，`app-server-client/src/lib.rs` 的 `request_typed`、`next_event`、`resolve_server_request`，`app-server/src/in_process.rs` | UI 发起有类型的请求，独立接收事件与服务端请求。Embedded 用内存通道驱动同一个 MessageProcessor。一次 turn 的受理回执和最终完成分别交付，审批能在流式输出期间到达。这里适合复用的是所有权与请求模式；Codex 的云接入、账号体系不属于本项目的依赖。 |
| 会话、MCP、登录和配置由谁执行？ | `app-server-protocol/src/protocol/common.rs`，`app-server/src/message_processor.rs`，`app-server/src/request_processors/` | `thread/resume`、`turn/start`、`fs/readFile`、`config/value/write`、`account/login/start`、`mcpServer/oauth/login` 均进入服务端处理器，登录完成等状态以通知返回。借鉴其操作边界，沿用本项目的 session 名称、设置注册表、MCP 实现和现有 SDK 线协议。 |
| 为什么断线后能继续？ | `app-server/src/message_processor.rs` 的 `connection_closed`，`app-server/src/thread_state.rs`，`app-server/src/request_processors/thread_lifecycle.rs` 的 `UnloadingState` | 关闭连接会清连接自身的资源，例如订阅和文件监听。线程的卸载判断同时看有无订阅和是否活动；全局 shutdown 另有入口。我们需要把订阅、控制权、任务运行三者分别管理。恢复终端连接与重启服务器后的历史恢复有不同保证。 |

## 本项目已有的基础和实际断点

**核心已经可以无 TUI 嵌入。** `crates/agent/Cargo.toml` 不依赖 TUI，`crates/agent/src/standalone/mod.rs` 组合运行时及宿主端口，`AgentApplicationService` 暴露会话、设置、Provider、MCP 等应用操作。`crates/app-server` 依赖 facade，`crates/app-server-protocol` 的生产依赖只有 serde 和 serde_json。无需重写 kernel、插件系统、模型 API 或历史存储。当前尚有交互端负责触发的业务流程，单向 crate 依赖本身无法保证无人值守时的行为一致。[嵌入契约](../site/content/docs/embedding.en.mdx) · [架构](../site/content/docs/architecture.en.mdx)

**交互入口始终拥有本地 Agent。** 在 `crates/cli/src/interactive.rs`，启动路径为 `Standalone::open → start → tui::run → standalone.shutdown`。`--in-process` 只将一部分调用换成进程内协议，并会在 `crates/cli/src/in_process.rs` 构造 `RemoteAgentService::rejecting`。在 `crates/tui/src/interface.rs`，即使传入 `TuiOptions.backend`，`run` 仍要求 `AgentRuntime` 和 `AgentHandle`，启动恢复、主题目录等也直接使用它们。`agent_bridge/backend/remote/mod.rs` 甚至通过本地 runtime 的 slot 取得事件泵的执行器。因此仅把默认 backend 改成 socket 无法解耦。

**服务端、协议和客户端已经有相当覆盖。** `crates/cli/src/app_server.rs` 提供 stdio、WebSocket 和本地 socket；后两者让多个连接共享服务与 Routes。stdio 的宿主以 EOF 结束，适合受控子进程。已有 `daemon start/status/stop/restart`、私有 socket、WS 握手鉴权、内存 carrier、远程插件的 direct/relay/tunnel/socket 和 Python、TypeScript SDK。现有 SDK 面向本机 socket 或自管 stdio 子进程，SDK 版本同步与 TUI 的 WebSocket 全功能是两项独立验收。已有 session 生命周期、历史分页、模型切换、MCP 快照、设置 catalog/view/write/action、文件和监听、工作树、review、goal、memory 等方法。应逐条核实 TUI 的实际调用者与参数。[方法表](../crates/app-server-protocol/src/method.rs) · [服务端分发](../crates/app-server/src/dispatch/mod.rs) · [现有 app-server 文档](../site/content/docs/app-server.en.mdx)

**三条可以直接定位的混用链路。**

1. 模型菜单在 `agent_bridge/model_list.rs` 经 backend 取得注册表，随后用本地 Agent 并发列每个 Provider 的模型。`agent_bridge/commands.rs` 的 `AgentCommand::SetModel` 直接调用本地 `set_session_model`。协议的 `session/set-model` 已支持 providerId 和 model，远程 backend 的另一路径却从原快照取 provider。需要贯通列表、交叉 Provider 选择、提交、快照、下一次推理。
2. `agent_bridge/mcp.rs` 的 Report 已走 backend，Login 用本地 handle，CancelLogin 丢弃 TUI 持有的 sender。`crates/agent/src/service/mcp/oauth_login.rs` 的一体化登录在运行该函数的机器绑定 `127.0.0.1`，另有 `oauth.rs` 的分步 start/complete/cancel。直接在服务器上调用一体化函数，笔记本浏览器的 localhost 回调仍会到达笔记本。
3. `agent_bridge/start.rs` 的普通输入走 backend，用户 shell 分支调用本地 `submit_user_shell_command_with_sink`。远程 backend 的 submit 只传 text，steer 忽略 images、turn ID 和 generation。`ContentBlock` 当前仅有 Text。即便画面显示的是远程会话，命令执行位置、图片和过期指令的语义都没有获得协议保证。

上述 `agent_bridge/` 路径位于 `crates/tui/src/`。同样的问题会发生在没有斜杠命令的入口，例如快捷键、会话选择器、右侧边栏、首次配置向导，以及设置中心写入后的自动刷新。

## 功能迁移清单

每行同时覆盖首次打开、读取、修改、刷新和错误返回。实施时从 `crates/tui/src/app_event.rs` 的 Op/AgentCommand、`commands/mod.rs` 的命令和别名、`app/` 的键鼠事件、`interface.rs` 的启动/退出，以及设置注册表的动态操作反查调用者。在表中记录接入的方法及贯通测试；生产 UI 的业务分支不得按本地/远程跳过。

| 领域、代表入口 | 现状与迁移工作 | 可观察的验收结果 |
| --- | --- | --- |
| 对话、图片、转向、中断、计划实施、用户 shell | 复用 session/create、prompt、steer、cancel。补输入块、附件、计划实施和 shell turn，保留完整的审批、工具进度、输出和结束原因。从 `agent_bridge/start.rs`、`steering.rs` 跟到事件接收。 | 纯远程从首条消息带图，到运行中带图 steer，再到取消指定 turn 均可操作；`!` 和工具在同一远程工作区执行。 |
| 会话管理和回放 | 已有 list/resume、归档/恢复/删除、fork、edit、rename、transcript、recent-messages。迁移启动 resume/--last、`/new`、`/clear`、标题建议、历史编辑、搜索、导出、复制上一答、收藏/筛选涉及的持久状态。核对 `interface.rs`、`agent_bridge/{sessions,commands,replay}.rs`。 | 首屏、历史和目标端一致；GUI 操作与快捷键到达同一服务。工具 presenter 在服务器运行，在实时和回放路径提供可绘制的结构，包含插件的 edit/diff 与命令详情。 |
| 模型、角色、上下文和推理 | 补 Provider 列模、刷新、测试与遗忘已学习的模型能力；统一 providerId + model、角色/模式/effort、上下文统计、recap、手动压缩、压缩缓存与告警。保留服务端模型窗口校准。 | 两端使用相同模型名但不同 Provider 时可准确切换；服务端新快照、实际请求和压缩策略吻合。自定义压缩提示词文件也由服务器解析。 |
| 设置、初始化、凭据 | 保留 `settings/catalog,view,write,action` 及分层、revision、shadowed 和重载语义。`agent_bridge/catalog.rs` 的写后刷新以及 `commands.rs` 的 TUI 偏好仍读写本机。把向导、动态集合/动作、记录编辑、配置修复、配置层/启动覆盖和警告接回服务器。 | 客户端无配置仍可完成首次设置。修改后立即读取远程生效值及其来源，重连仍在；另一客户端过期修改能获知冲突。 |
| MCP、Provider 鉴权、Skills、Hooks、插件/市场 | 快照、状态、部分包权限及设置已有协议。配置走现有注册表；OAuth、MCP 连接/重试与诊断、插件安装更新/移除、签名确认、市场和 Skills 可用性、hooks 的批准及其持久化，逐项对接 facade。核查 `agent_bridge/{mcp,plugins,hooks,providers,mentions}.rs`。 | 添加服务器、写凭据、登录、看到工具、在 turn 中调用并登出，全程作用于远端。仅安装在远端的自定义插件和 Skill 也可在设置、提及和实际执行中使用。 |
| 工作区、文件、Git、工作树 | fs/roots、list、read、watch 和 worktree/create、bind 已有。补文件搜索、mentions、Git 状态/diff、工作树列举与移除、`/init`、导出写文件；清理 `file_search/`、`get_git_diff.rs`、`agent_bridge/{workspace,sidebar_files,sessions}.rs` 的本地探测、Git 命令和文件写入。 | 远端路径即使与本地同名也始终读写服务器；本地无 Git/仓库时仍可预览、搜索、刷新和创建工作树。相对路径、Windows 路径、越界拒绝都由服务器解释。 |
| 主会话、side、子 Agent、目标、Advisor、review、memory | 已有目标读写、review/start、Advisor 状态、memory 部分操作。补 side 创建/恢复/关闭、主子会话订阅、子请求回答、Advisor 调用/启停、命令中心跨会话操作。审计 `agent_bridge/{side,side_prompts,subagents,children,agents,sessions}.rs`。 | 侧栏与主窗口共享端点；切换显示不影响原任务。断开后子任务完成可唤醒父会话；查看子会话和回答子请求不抢走主会话事件。 |
| 后台终端、任务、权限与沙箱 | background/tasks、权限快照、审批答复已有。补任务/终端的详情、输出、停止/清理、wake 控制、按会话树订阅。授权审批和进程 receipt 保持核心校验。Windows 沙箱安装由服务器上的受权安装流程处理，返回进度或需服务器操作员进行 UAC 的指示。 | `/tasks`、`/ps`、`/stop`、`/clean` 与审批面板只操作目标服务器的执行器；Linux 终端连接 Windows 时依据服务器报告展示能力。 |
| 诊断、维护与呈现 | `agent_bridge/settings.rs` 含本机警告，`maintenance.rs` 和 CLI 回调负责 doctor/更新。远端 Agent 的诊断、版本、更新检查/安装交给服务宿主，显式授权并显示目标。主题资源、键位、布局、原始显示、状态栏等持久偏好由所连服务保存，终端本地应用。 | 远程 doctor、服务升级和警告指向正确机器；嵌入宿主可声明由宿主管理更新。客户端主题切换即时可见且重连可恢复。 |

只在客户端发生的动作有终端绘制与尺寸探测、选区、滚动、鼠标、输入法、系统剪贴板、打开浏览器，以及外部编辑器编辑尚未提交的草稿。复制从服务器获取内容再写入本机剪贴板；`/export 路径` 由服务器在目标位置创建文件并保留同名拒写语义。粘贴本地图片先明确作为本机输入读取，再传内容给服务器；选择工作区文件则传服务器路径或句柄。远端自定义主题等资源取自服务器后交给客户端渲染，不能用收到的服务器路径打开客户端文件。端点地址、访问该端点的凭据引用、本机终端临时状态可保存在客户端；它们与用户通过设置中心编辑的远程 Agent 配置分开。

## 目标依赖和部署

```text
终端进程（TUI、客户端事件循环）
    │ 类型化的应用请求、回执、事件、服务端请求及答复
    ▼
共享协议客户端 ── 本机私有 socket 或远程 WebSocket ──► AppServer
                                                          │
独立服务器宿主 ── 组合运行时、持有服务 ────────────────────┤
                                                          ▼
嵌入宿主 ── AgentRuntime / AgentHostPorts ───────► AgentApplicationService
                                                          │
                                         kernel、工具、插件、存储、执行器
```

- **协议和类型。** 保留 `app-server-protocol` 作为 wire 契约。将 UI 确实使用的会话、事件、设置、工具展示等纯数据类型移到无运行时依赖的合适公共模块，两端显式作 wire 转换，嵌入 facade 可重导出。尤其要去掉协议以 Value 返回而 UI 又依赖整个 facade 反序列化的反向耦合。插件自定义配置等确有开放结构的字段保留 JSON。终端行、颜色、widget 不进入协议。
- **共享客户端。** 建议新增 `hanafubuki-agent-app-server-client`，从 `crates/plugin-remote/src/` 的 connection、framing、driven 和 service 模块提取连接、请求关联、通知、重连与游标逻辑。TUI 和驱动其他 Agent 的 remote 插件都使用该客户端。remote 插件继续负责工具注册与插件策略，TUI 连接服务器无需激活任何本机插件。SDK 复用相同协议语义。客户端有自己的异步执行器/事件流，网络 I/O 不在绘制线程等待。
- **服务和宿主。** AppServer 仅负责协议解码、授权、调用与投递；模型选择、设置变更、MCP 登录、会话并发校验、路径解析、工具执行和插件 presenter 归 facade/原领域。standalone 服务器是日志、宿主 ports、执行器和运行时的拥有者。嵌入宿主可直接使用类型化 facade，不要求监听或启动 daemon；需要远程控制时在已有 service 上挂 AppServer。无终端时仍可按宿主策略处理审批和后台任务。
- **二进制和启动。** 可以继续发布一个 `hanafubuki-agent` 可执行文件，以不同 argv 进入 TUI 和服务两个 OS 进程；不要求两个安装包。TUI crate 可单独编译，生产依赖树不可到达 facade、kernel、服务实现、remote 插件。纯服务/嵌入构建不可引入 TUI/终端库；CLI 的组合根可用 feature 或拆分入口满足纯服务构建。进程内 carrier 保留给嵌入和一致性测试；现有交互 `--in-process` 在双进程切换时退出正常 TUI 入口，同步更新帮助、示例和宿主 API。

## 协议与服务行为

### 启动、权限和地址

默认交互启动（含 resume）先确定目标和协议版本，再获取服务器能力、设置与会话，不提前启动 Agent 或加载本机工作区。建议新增交互选项 `--connect <endpoint>`，与当前非交互 remote 子命令区分；`/remote local` 连接本机 daemon。指定远程失败时保留端点、给出原因和重连操作。恢复提示须带端点和服务器 session ID，禁止把令牌写入提示。

当前 `daemon.rs` 先 probe，再启动同一可执行文件并等 initialize；`default_socket_path()` 基于 XDG_RUNTIME_DIR 或 temp，路径未包含数据目录，启动子进程显式转交的全局参数仅有 data-dir。默认交互化之前，应把 daemon 的发现、启动、status/stop/restart 和真实连接统一到同一实例解析。以用户私有目录及规范化 data-dir 确定实例，握手回报可核对的实例身份；并发首次启动由同一启动锁串行，在锁内复查就绪并由唯一服务绑定。复用本地 socket 在 Unix 的属主权限、Windows 的私有 DACL/实际连接对端校验；验证父终端关闭或进程组收到挂断后服务仍存活。现有数据目录锁是共享锁，不能拿它充当 daemon 的单实例锁。[daemon 启动](../crates/cli/src/daemon.rs) · [socket](../crates/app-server/src/transport/socket.rs) · [数据目录锁](../crates/agent/src/data_dir_lock.rs)

启动参数按归属传递。模型、角色、权限、工作目录、附加根和 instructions 文件是服务端解释的会话请求；新会话首次提交前原子应用，恢复旧会话遵循原有覆盖/确认语义。`--no-alt-screen` 是客户端终端参数。本机自动启动应保留当前调用目录体验，显式远程未传目录时使用服务器默认目录。`-p`、`-c` 应保留其原有临时层作用域，不能悄悄改共享服务器的持久配置；需要实例级设置的启动选项（如 safe mode、日志或不支持会话级的覆盖）在本地启动时选择匹配的实例或要求明确重启，在已有远程连接上说明所需的服务启动参数。客户端不得按本机语法规范化另一平台的路径。

保留本地 socket 的用户边界及 WebSocket 在握手阶段的 capability-token/signed-bearer 校验。跨机承载凭据使用 WSS（客户端构建启用 TLS 并验证服务证书，可由反向代理终止 TLS）或受保护的隧道。区分三种授权：进入服务的凭据、服务器访问 Provider/MCP 的凭据、对单个工具动作的批准。当前认证面向同一受信任操作者，并非多租户账户系统；有权控制该实例的人可按服务政策管理它。管理、密钥读取和服务停机应在已授权的管理连接执行，普通会话订阅不能获得管理权。

### 复用哪些方法，需要增加什么

方法名带“拟”的是设计名。优先扩展现有类型与方法；对一个设置动作已有注册表处理器的，直接调用 `settings/action`。避免为每个菜单复制一套服务 API。

| 场景 | 契约与结果 |
| --- | --- |
| 握手/首屏 | 扩展 initialize 响应，返回服务实例、平台、协议版本、支持的能力；获取首屏需要的有效偏好、默认工作区和告警。新客户端遇不兼容的服务明确提示升级。当前协议版本为 1，initialize 只接受匹配的版本；新增可选字段可协商，破坏性变更统一升级版本，配套更新 SDK/插件和服务探针，明确旧版可用范围。 |
| 对话/管理 | 保留 sessionId、turnId、generation、revision、sequence 的不同含义。模型切换传调用者选中的 providerId/model 及所见 revision，返回服务端新快照。steer/cancel 明确绑定所见 turn 和 generation。拟补 `providers/models`、`session/compact`、`session/shell`、计划实施、子会话操作及上下文查询；复用原 facade 调用与错误。配置与模型写入的冲突返回最新 revision 供重读，避免自动覆盖。 |
| 附件与副作用 | 扩展 prompt/steer 输入块，支持文本和附件引用。客户端本地图片通过内容上传，服务端校验格式/大小、绑定会话并持有副本，复用已有附件和历史清理；远程工作区图片由服务端按其路径边界读取。依据现有图像上限与传输帧容量选择分块，受理前保留可重试输入。网络掉线时对已发未回执的 turn 通过客户端操作 ID/服务端受理记录辨认并查询结果，禁止盲重发 shell、prompt 或插件安装等有副作用的调用。 |
| 工作区与实时状态 | fs 读取/监听沿用既有协议，加入服务端文件搜索、git diff/status、工作树列表/删除等必要操作。监听按连接释放，重连重建并重读文件。服务器返回平台原生显示路径、结构化条目、错误以及适合展示的工具结果。任务、子会话树、插件/MCP 与有效设置变化通过事件或按 revision 失效后重读；一次写后的读回也必须走同一端点。 |
| 长操作 | 目前 `AppServer::serve` 在单连接循环里 await 每次 handle。登录、review 或安装若一直占着 dispatch，同一连接的取消和审批无法及时送达。对这类工作返回受理与任务/flow ID，在服务端运行并发出进展、结束和错误；保持同一会话的变更次序。普通查询可直接返回，不增加无需求的任务框架。 |
| 错误和断流 | 区分鉴权失败、版本不合、未启用的插件/平台能力、过期 revision/turn、失去控制权、上游服务错误、连接中断。UI 可按原因重读、重连或请求用户操作。事件泵区分 broadcast 的 Lagged 与 Closed，分别补读和退出；当前 `backend/remote/pump.rs` 对 recv 错误统一 continue。慢客户端不可阻塞核心线程，补读依托会话 journal 与历史。 |

### 鉴权与 MCP OAuth 的跨机交互

Provider 的现有配置包含 API token 和附加请求头；`service/provider/mod.rs` 明确 registry 可读明文，`dispatch/manage.rs` 对 registry 和 settings/view 直接序列化，`service/settings/mcp_secrets.rs` 的目录记录也带值。将这些返回面一并审查。默认列表、快照、通知返回显示信息和“已设置”标识；修改秘密区分保留、替换和删除。已有表单若支持主动查看/复制，保留为显式授权、按字段读取，避免整份配置或其他记录的秘密进入客户端缓存。Provider 测试、列模、推理和 MCP 工具调用都在服务器使用其凭据，OAuth 刷新材料由服务器 SecretStore 管理。按现有日志政策遮蔽凭据、认证头和回调参数。

使用已有 MCP 分步 API 实现浏览器在另一台机器上的闭环。客户端在自己的 loopback 分配短期回调端口，把实际 redirect URI 交给服务端；服务端创建 flow，持有 state、PKCE 材料和目标 MCP，返回 flowId 与授权 URL。客户端展示/打开 URL，接收回调后经已认证通道提交完整 callback URL 与 flowId；服务端调用已有 complete，校验 flow/回调、交换和保存令牌、刷新 MCP 快照，返回结果。取消、超时或重复回调由已有流程收敛，客户端关闭临时 listener，不得显示误成功。客户端退出导致浏览器回调无法完成时，重连显示 flow 状态并允许取消/重新登录。服务器本地浏览器或已有可信回调入口可沿用原路径。用两个分离的 loopback 环境测试；无浏览器的服务器不应阻碍该流程。[分步 OAuth](../crates/agent/src/service/mcp/oauth.rs) · [现有 loopback 登录](../crates/agent/src/service/mcp/oauth_login.rs)

### 所有终端断开时谁负责工作

1. **分开工作、连接与控制权。** 服务端持有 turn、进程、审批、提问、后台作业、会话树及真实 generation。连接仅持有订阅、发送通道、临时文件 watch 和握手能力。已有 `Routes::hold/release` 可复用，但 `known()` 当前只查该连接曾登记的 Sessions；resume 的 hold 会登记空的 running turn，steer/cancel 又从这张连接表取 running。新连接应能从核心取得正在运行的 turn，接管时旧连接立即失去写权限。保持现有单控制者模型，子会话/旁观读取使用订阅，应答时按服务端权属及精确身份校验。
2. **先能继续，再能看见。** 主动退出 TUI、EOF、网络丢失均 detach，只清本连接；中断快捷键针对当前 turn，显式 stop 才改变服务生命周期。已进入核心的 shell/工具/MCP 和子 Agent 继续按原策略运行。现在 `agent_bridge/background.rs` 仅在正在显示的会话收到 Woken 时提交 wake turn；standalone 默认 background sink 是 Noop，exec 也有自己的 wake 提交逻辑。将“接收唤醒并在允许时提交”的职责放进可由 standalone/server 和嵌入宿主使用的驱动，保留暂停、review/压缩期间延后及重试语义；同一个 runtime 只能有一个 wake 消费者。让 UI 只订阅结果。客户端未发的草稿和已经被系统接受的排队消息要在界面可区分；凡对用户承诺已排队的工作交由服务器持有。
3. **离线期间的人机交互。** `sink.rs` 每次按 Routes 找 outbound，但 EventForwarder 还保留发起连接的 capabilities、Sessions 和 Pending；approval/question 又有独立通知路径。把待处理请求的权威状态留在核心，通过 resume/查询重建当前有效请求（含子会话），复用 requestId、turnId、generation 和到期语义。显式配置的非交互拒绝策略继续生效，交互终端临时掉线只进入等待，超时按现有内核规则处理；过期、重复或原控制者回答均不可执行工具。
4. **补齐观察间隙。** 客户端以“实例 + 服务端 session ID”定位，保留最后实际消费的 sequence。当前 TUI 的 Remote 为每个 peer 重编号，需清理跨端点缓存及旧事件，重连新 TUI 也要能按原服务端 ID 打开。resume 建立路由、返回快照/turn/待答请求和一致的补读边界；对同时到达的实时事件按 session/sequence 排序去重。journal 为有界缓存，落后太久时回读分页的已提交 transcript、活动状态并重新订阅。不承诺历史未保留的瞬时进度逐字重放。服务端崩溃重启按既有持久历史和进程回收契约恢复，明确显示中断，不悄悄重跑命令。
5. **服务停止。** `[appServer].idleExitMinutes` 默认 0，保留显式空闲策略。当前 `turn_running` 仅读一页 200 条历史摘要且读取失败会判空闲。drain/idle 改查运行时实际活动，包括后台唤醒、子任务、待决交互及仍由服务托管的进程，停止时先拒绝新工作、等待现存工作再由服务宿主 shutdown。区分当前 socket 的 process shutdown 与 WebSocket 上只影响连接的 shutdown；服务级 stop 须明确能力/权限。更新或重启沿用 drain，重连后核对实例与协议版本。

当前任务面板就是端点混用的实例：`agent_bridge/tasks.rs` 的读取通过 backend 获取任务树，CloseAgent、CloseTerminal 和 Resume 却调用本地 handle。应同时验证读列表和操作列表中的每一种对象。

相关实现见 [路由](../crates/app-server/src/routes.rs)、[事件转发](../crates/app-server/src/sink.rs)、[会话恢复](../crates/app-server/src/dispatch/sessions.rs)、[后台唤醒](../crates/tui/src/agent_bridge/background.rs) 和 [监听与退出](../crates/cli/src/app_server.rs)。

## 实施顺序与退出条件

| 阶段 | 改动和依赖 | 完成判据 |
| --- | --- | --- |
| 1. 建立基线 | 在现有 app-server 的真实 service 和测试 Provider 上，重现跨 Provider 选择、图片、shell、重连接管、无客户端 wake 的缺口。登记所有命令/别名、快捷键、设置动作与后台回调的调用路径，标注 UI 本地动作。将现有已能工作的协议行为固定为回归用例。 | 每项有客户端入口、服务操作、现有/缺失 RPC、验收用例；能区分“已有方法但入口绕过”与“协议缺能力”。 |
| 2. 分离客户端 | 抽取公共请求/通知客户端及必要的纯数据类型；remote 插件改为消费者。提供不要求本地 Agent 的 TUI 会话连接和自有异步执行器，先通过内存 carrier 验证，再接 socket/WS。把交互 client 的审批、问答在握手前接好。 | 最小客户端在没有本地 Agent 的进程中完成握手、文本 turn、审批、问答和事件订阅；remote 工具、两套 SDK 和原 Rust 嵌入入口继续工作。 |
| 3. 把运行所有权移到服务 | 改当前 Routes、Sessions、EventForwarder 和后台 wake 接线；定义 resume 的活动身份、补读边界和待答请求；隔离订阅、写控制权、detach、drain 与显式 cancel。补齐核心/宿主独立驱动，移除重复消费者。 | 长 turn 与子任务在零连接期间继续；新连接能接管、补读、steer/cancel、处理子审批。失去控制权的连接不会影响工作。 |
| 4. 纵向接通业务 | 按清单逐组交付：对话/附件/历史 → 模型/设置 → Provider/MCP 鉴权 → 工作区/Git/执行 → 多 Agent 与任务/诊断/维护。每组同时修改 facade（已有 API 则复用）、协议、dispatch、共享 client、实际 TUI 入口与 SDK 相关契约。把 presenters、配置文件解析和副作用逐个移出 TUI。 | 每组的创建、读取、写入、重读、失败/取消均经过同一端点；WS 和本地 socket 使用相同调用。没有用缺省空列表或禁用按钮掩盖漏接。 |
| 5. 切换启动和拆依赖 | 当远程清单全绿，再将默认交互 CLI、resume、首次配置、维护和 `/remote local` 切到连接流程；补实例发现、参数归属、无终端启动和干净退出。去掉生产 TUI 的 Local、AgentHandle、AgentRuntime、facade/插件依赖和绕过 backend 的分支。审查其他 CLI 命令与常驻服务并行操作同一会话的情况；涉及在线状态或进程归属的操作委派给正在服务的实例，保留 headless exec/嵌入原有可独立使用的契约。 | 默认 TUI 与服务 PID 不同；单独构建客户端不会拉入核心，服务端可在无 tty 环境运行。指定远程目标时本地完全不启动 daemon；现有历史可打开。 |
| 6. 联调与收尾 | 对 SDK、remote 插件、CLI、TUI 和嵌入样例做兼容验证；更新双语 architecture、embedding、app-server、remote-control-protocol、terminal-interface、配置/CLI、SDK 说明及相关仓库检查。 | 完成以下验收，附平台和传输的实际证据，再删除这份临时计划。只有默认切换前的开发阶段可保留旧直接路径。 |

## 验收设计

测试优先复用 [内存 carrier 与真实服务](../crates/app-server/tests/one_process.rs)、[两个 Agent 与 WebSocket](../crates/app-server/tests/two_agents/main.rs)、[本地 socket](../crates/app-server/tests/socket_transport.rs)、[客户端重连](../crates/app-server-client/tests/reconnect.rs) 和 [MCP OAuth](../crates/agent/src/tests/tools/mcp_oauth.rs)。现有内存测试便于检查协议，独立进程和两台机器的行为需要另测。

1. **证明进程与依赖分离。** 用 Cargo metadata 的生产依赖遍历和 `cargo tree -p hanafubuki-agent-tui -e normal` 检查传递依赖，在 xtask 的依赖检查里固定允许方向。单独构建嵌入示例、无 TUI 服务器和客户端。通过 PTY 启动默认 TUI，两次连接同一 data-dir 只生成一个服务 PID；另一 data-dir 连到另一实例。结束 TUI 进程或关闭其控制终端，原服务 PID 仍可响应 initialize。
2. **证明“操作只发生在远端”。** 客户端和服务器用独立 HOME、配置、工作区、环境变量、凭据存储；放置同名不同内容的文件和 Provider。客户端不给可运行的 Provider/MCP，显式连接远端。经真实 TUI 操作首轮配置、列模/切换、调整模型/角色/权限和设置、发送图片、执行 shell、读写文件、导出、查看 diff、管理 worktree、调用 MCP。分别断言服务器磁盘/实际请求/工具输出和客户端工作区、配置的前后差异。仅在客户端制造同名资源应无效果。
3. **证明断线语义。** 对同一慢 turn 分别测试正常退出、杀掉客户端和物理断连。分别在受理回执之前/之后、工具输出中、等待父/子审批、提问、后台 wake 时断开。重新启动一个全新 TUI，验证原服务器 ID、同一 turn、分页历史、待答请求、按序补读、不重复执行，然后 steer 或 cancel。在同一 TUI 切换两个有重号 session 的端点时，检查延迟到达的旧通知不会污染新会话。
4. **证明会话和后台任务独立。** 两个控制终端分别操作不同会话的 cwd/模型/任务；一个终端接管另一会话后旧写操作得到确定错误。所有客户端离线，运行 shell、子 Agent、已接受的排队工作和 goal/wake；待答时等待而不擅自批准，处理后继续。验证覆盖 review/压缩与唤醒同时发生、journal 窗口被越过、最后一次 resume 与实时事件交错、watch 重订阅。人为让活跃工作落在历史列表第一页以外，确认 idle/drain 不会杀掉它。
5. **证明鉴权和跨平台能力。** 测试错误/过期 token、未授权管理、重复/失效的 OAuth callback、取消/重试、秘密保持/替换/删除、插件拒绝权限。用独立网络环境发起一次完整浏览器登录和服务端 MCP 工具调用；检查日志/通知无 token 与认证头。Linux、macOS、Windows 验证本机 daemon 继承、终端关闭、socket 权限与重新连接；至少一组异构客户端/服务器验证路径、目录选择、Git 和平台能力归属。
6. **证明三种宿主和恢复契约。** 同一组业务契约分别经嵌入 facade、内存 AppServer、真实 socket/WS 执行，比较最终会话、配置和已提交历史。stdio SDK 验证 EOF 仍符合该宿主生命周期。断开客户端和重启服务器分开测试；后者验证历史恢复、进程清理、未完成操作的真实状态。验证旧版协议的明确错误、符号相同但服务实例不同的恢复指引，以及显式 stop/restart 的 drain。
7. **发布门槛。** 每一批用受影响 crate 的真实测试、协议契约和 SDK 测试验证。默认切换前跑仓库的 fmt、workspace check/clippy/test、xtask check、两套 SDK 和站点检查，在 CI 覆盖三平台。保存覆盖清单、进程 PID、端点与会话 ID、服务器端最终快照和磁盘断言；不得将一次成功发送消息当作整个 TUI 的功能验收。

## 阶段复核记录

| 范围 | 已验证的路径 | 仍需验收 |
| --- | --- | --- |
| 连接、控制权和后台 | 公共 Rust 客户端、运行中接管、父子会话待答恢复、离线 wake、重连补读、后台进程及 drain 均有服务测试 | 服务器已受理的排队输入、受理回执丢失、服务重启与断线的提示 |
| 会话和工作区 | 模型、角色与创建参数、配置动作、MCP OAuth、附件、shell、压缩、review、side、任务、Git、导出、历史呈现及文件监听走所连接的服务 | 异构平台路径、配置目录与凭据的批量返回、维护命令和真实跨机验收 |
| 部署 | 默认交互由独立终端连接按数据目录寻址的 daemon。Linux PTY 测试杀掉终端后重连原 PID。认证 WS 的 PTY 使用独立客户端目录并恢复服务器会话 | 单独编译纯客户端与无 TUI 服务、其余 CLI 命令同在线服务协作、macOS 和 Windows 验证 |
| 收尾 | 提交按功能保留，测试在对应 crate 中 | 按功能表再审代码、完整测试、双语正式文档及计划移除 |

## 实施基线记录

当前命令注册表共有 60 个入口。按注册顺序列出命令和别名，便于与上面的领域清单交叉核对。

- `/advisor`，`/advisor-off`，`/advisor-manual`，`/advisor-settings`、`/advisor-models`，`/advisor-stats`，`/model`，`/effort`，`/providers`，`/mode`，`/role`。
- `/permissions`，`/approve`，`/setup-default-sandbox`，`/skills`，`/rename`，`/new`，`/archive`，`/delete`，`/resume`，`/fork`。
- `/worktree`，`/init`，`/compact`，`/compression`，`/recap`，`/review`，`/side`、`/btw`，`/sidebar`，`/close`，`/maintenance`。
- `/subagents`，`/tasks`，`/agents`，`/goal`，`/copy`，`/export`，`/diff`，`/mention`，`/status`，`/context`。
- `/pwd`、`/cwd`，`/cd`，`/plugins`，`/remote`，`/mcp`，`/hooks`，`/raw`，`/theme`，`/statusline`，`/title`。
- `/tui`，`/config`，`/keymap`，`/presets`，`/memories`，`/warnings`，`/ps`，`/stop`、`/clean`，`/clear`，`/exit`、`/quit`。

独立连接基线用例 `a_fresh_client_can_resume_and_prompt_after_the_first_disconnects` 通过真实 WebSocket 及测试 Provider 完成两轮对话。第一个客户端释放连接后，全新客户端按服务器 session ID 恢复并继续提交。测试监听器复用与生产 WebSocket 相同的进程级 Routes。运行中接管及离线唤醒另行验证。

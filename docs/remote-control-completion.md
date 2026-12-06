# 远程控制：补齐与跨机模式（实施计划）

## 背景

`remote` 插件（`crates/plugin-remote`）已经可用：宿主通过 `ctx.remoteAgent`
驱动 WebSocket 上的 DeepSeek Harness agent。已完成的部分不再描述。本计划处理
四项遗留：

- **A** 补 `session/query`（斜杠命令路由）
- **B** 补 `user-question/ask`（向人提问的应答）
- **C–E** 跨机：增加 `mode`，实现 `direct` / `tunnel` / `relay`

## A. `session/query`

现状只有 `session/prompt`，它不路由斜杠命令。`query` 才识别 `/compact`、
`/permission <preset>`、`/plan`、`/goal`，且返回两种形态。

```ts
session/query { sessionId, contentBlocks, timeZone? }
  → { kind:'prompt',  messageId }        // 普通输入，排队回执
  → { kind:'command', execution }        // 原生命令
```

实现要点：

- `protocol.rs` 加 `SESSION_QUERY`；结果用 `enum QueryOutcome { Prompt { message_id },
  Command { execution: serde_json::Value } }`，`execution` 保持不透明（上游会演进）。
- **未知 `kind` 不得 panic**：返回 `InvalidRequest` 并带上原始帧片段，让调用方看见
  对端多给了什么。
- `service.rs` 加 `query(session_id, text, time_zone)`。
- 测试：两种结果各一；未知 kind；缺字段。

## B. `user-question/ask`

现状 `capabilities.userQuestions` 恒为 false，对端若仍发来会得 `-32601`。

```ts
user-question/ask { requestId, sessionId, questions } → answers | { cancelled: true }
user-question.cancelled { requestId, sessionId }        // 服务端撤回
```

实现要点：

- 新增 `QuestionAnswerer` trait，与 `ApprovalDecider` 同构（同步、fail-closed）：
  没有 answerer 时回 `{ cancelled: true }`，绝不假装有人答了。
- `RemoteConfig.user_questions` 真正进 `initialize.capabilities`。
- 收到 `cancelled` 后，该 `requestId` 的迟到答案必须作废（否则等于授权了一个
  已被撤回的提问）。
- 测试：应答、取消后迟到答案作废、未配置时 fail-closed。

## C. `mode` 配置

```toml
[pluginOptions.remote]
mode = "direct"   # direct | tunnel | relay（默认 direct，兼容旧配置）
```

- `direct`：现状行为，直连 `url`。
- `tunnel`：拉本地 SSH 隧道，连 `ws://127.0.0.1:<localPort>`。
- `relay`：连中继，由中继转发到后端。

`RemoteAgentService::connect` 按 `mode` 决定"先准备通道，再连"。三种模式共用同一套
连接与分帧逻辑，只有"端点从哪来"不同。

## D. `tunnel`（内建 SSH 管理）

参考 `vscode/extensions/tunnel-forwarding/src/extension.ts`：spawn 子进程、按行读
输出、状态机、退出/错误处理、空闲超时、显式重启。那里靠 CLI 的 stderr
`port_format` 判定启动成功；`ssh -N -L` 没有等价信号，因此这里改用
**spawn + TCP 探测重试**：只有 `127.0.0.1:<localPort>` 上真的能 connect，才认为
隧道可用。

状态机：

```text
Inactive --start--> Starting --probe ok--> Active
                        |                    |
                        +--probe timeout--> Error
                        +--child exit/err--> Error
Active --child exit--> Error --backoff--> Starting
Active --idle timeout(no attempts)--> Inactive (kill child)
```

配置：

```toml
[pluginOptions.remote.tunnel]
host = "build-box"            # 必填
user = "dev"                  # 可选，省略则用 ssh 配置
port = 22                     # 可选
identityFile = "~/.ssh/id"    # 可选；默认用系统 ssh（读 ~/.ssh/config 与 agent）
remotePort = 8765             # 必填：对端 WS 端口
localPort = 0                 # 0 让系统挑，否则固定
options = ["-o", "BatchMode=yes"]  # 追加的 ssh 参数
probeTimeoutSeconds = 10
idleStopSeconds = 300
```

要点：

- 用 `tokio::process::Command`，`kill_on_drop(true)`，并在 `ctx.defer` 里显式 kill。
- stderr/stdout 逐行读进日志（**不解析语义**，只作诊断）。
- 探测：`tokio::net::TcpStream::connect` 带重试与总超时；`BatchMode=yes` 默认加上，
  避免 ssh 卡在交互提示。
- 子进程退出必须让当前的连接尝试失败并进入 Error，而不是静默重连到死端口。
- 凭据**不落配置**：默认系统 ssh 的 config/agent；仅可选 `identityFile` 路径。

## E. `relay`（帧中继）

新独立包 `~/code_workspace/dsh-ws-relay`（与 `dsh-ws-transport` 并列），因为它
部署位置不同：它要能被客户端从外部到达。

设计：

- 只做**帧中继**：不解析业务 JSON-RPC 语义，只按行搬运字节。协议演进不需要改中继。
- 一条客户端连接配对一条后端连接（`initialize` 每连接一次，配对必须稳定）。
- **双 token**：客户端对 relay 用 relay token；relay 对后端用后端 token。中继者
  不接触后端凭据以外的东西，客户端也不知道后端凭据。
- **默认拒绝无 token 连接**，并有连接数上限；配置可显式放开（
  `allowAnonymous = true` / `maxConnections`），用于受信内网。
- 后端不可达时明确回错并关闭，不静默挂起。

本仓库侧配置：

```toml
[pluginOptions.remote]
mode = "relay"
url = "wss://relay.example/session"   # 中继地址
token = "client-side-relay-token"
```

## 安全边界（三种模式共同）

- 默认只连 `127.0.0.1` 或显式配置的主机；不提供"绑 0.0.0.0"的开关。
- `tunnel` 的本地端口只绑 loopback。
- `relay` 默认要求 token 与连接上限；放开必须显式配置。
- 审批与提问一律 fail-closed。

## 验收

- 每个阶段：`cargo fmt --all --check`、`cargo clippy -D warnings`、
  `cargo xtask check`、`cargo test -p hanafubuki-agent-plugin-remote`
- D、E 各加端到端：假 ssh 脚本驱动状态机；relay 真实转发客户端↔假后端
- 站点文档与协议页同步更新（双语）

# 把 Agent 导出给第三方应用

本计划把 `app-server` 从「本仓库自己用的协议」变成「第三方应用可以据以开发的接口」，
并把 codex 已经验证过的三块搬过来：跨平台 Unix domain socket、分级认证、官方 SDK。

范围：阶段 1–4 全部排期。阶段 4（远端 Agent 作为模型工具）**默认关**，但本次一并实现。

---

## 一、现状（已核实）

### 1.1 今天能导出的形式

| 形式 | 入口 | 代码 |
| --- | --- | --- |
| JSON-RPC over stdio | `app-server`（`--transport` 默认 `stdio`） | `crates/cli/src/app_server.rs:27` |
| JSON-RPC over WebSocket | `app-server --transport websocket --port --token-env` | `crates/cli/src/app_server.rs:48` |
| 事件流 | `exec --json`（JSONL） | `crates/cli/src/exec/` |

协议面：`crates/app-server-protocol/src/method.rs` 有 **71 个方法常量**，客户端与服务端两侧都已实现。

### 1.2 五个缺口

1. **只能绑 loopback**：`crates/cli/src/app_server.rs:66` 写死 `([127, 0, 0, 1], args.port)`。
2. **单一共享 token，且凭据走 URL**：`crates/app-server/src/transport/websocket.rs:38` 是
   `token: Option<String>`，校验发生在握手时的查询参数 `?token=`（同文件 `presented_token`，`:220`；
   客户端在 `crates/plugin-remote/src/connection.rs:276` 的 `endpoint_url` 里拼出来）。
   无法区分调用方、无法单独吊销、无法限权；查询参数里的凭据还会落进日志与代理记录。
3. **没有守护进程**：一个进程一个连接（`app_server.rs:73`，每个连接 `service.clone()`），
   进程生命周期绑死在使用者手上。
4. **没有 SDK**：仓库没有 `sdk/` 目录。
5. **协议没有稳定性承诺**：`json-events.mdx` 有 `## Compatibility [#stability]`，
   `app-server.mdx` 没有（已 grep 确认 0 处）。

### 1.3 codex 对应做法（已核实）

| 缺口 | codex 的做法 | 关键文件 |
| --- | --- | --- |
| 绑定 | `start_websocket_acceptor(bind_address, …)`，非 loopback 且无认证直接拒绝启动 | `app-server-transport/src/transport/websocket.rs:160` |
| 认证 | `capability-token` / `signed-bearer-token` 两档，握手期校验 `Authorization: Bearer` | `websocket-auth/src/lib.rs`（481 行） |
| 守护进程 | `app-server daemon start/stop/restart/status` + Unix 控制 socket（`0600`） | `app-server-daemon/src/`、`app-server-transport/src/transport/unix_socket.rs` |
| 跨平台 socket | `codex-uds`：unix 用 tokio+libc，windows 用 `uds_windows`+`windows-sys` | `uds/src/lib.rs`、`uds/src/windows_*.rs` |
| SDK | `sdk/typescript`、`sdk/python`：`Codex → startThread()/resumeThread() → run()/runStreamed()` | `sdk/typescript/src/{codex,thread,events}.ts` |
| 稳定性 | 传输可插拔、协议只有一套 | `app-server-transport` 与 `app-server-protocol` 分离 |

---

## 二、阶段 1：认证与绑定

目标：第三方能安全地对这套协议编程。**不改协议本身**。

### 2.1 新增 crate `crates/websocket-auth`

照 codex 的 `websocket-auth` 移植，保持「加载一次、变更不热更新」的语义。

公开面：

```rust
pub struct WebsocketAuthArgs;          // clap: --ws-auth / --ws-token-file / --ws-token-sha256
                                       //       --ws-shared-secret-file / --ws-issuer
                                       //       --ws-audience / --ws-max-clock-skew-seconds
pub enum WebsocketAuthCliMode { CapabilityToken, SignedBearerToken }
pub enum WebsocketAuthConfig;          // 两种模式各自的来源
pub enum WebsocketCapabilityTokenSource { TokenFile { .. }, TokenSha256 { .. } }
pub struct WebsocketAuthPolicy;        // 加载后的策略，Clone + Debug（Debug 不打印秘密）
pub struct WebsocketAuthError;         // status_code() + message()（&'static str）

pub fn policy_from_settings(&WebsocketAuthSettings) -> io::Result<WebsocketAuthPolicy>;
pub fn is_unauthenticated_non_loopback_listener(SocketAddr, &WebsocketAuthPolicy) -> bool;
pub fn authorize_upgrade(&HeaderMap, &WebsocketAuthPolicy) -> Result<(), WebsocketAuthError>;
```

校验语义（照 codex `lib.rs:288` 起）：

- `CapabilityToken`：`sha256(bearer)` 与策略里的摘要做**常量时间比对**（`constant_time_eq`）。
  来源是 token 文件，或直接给十六进制摘要。
- `SignedBearerToken`：`jsonwebtoken` HS256，`DecodingKey::from_secret`。
  先关掉库自带的 `exp`/`nbf`/`aud` 校验，再手动校验：
  `now > exp + skew` → expired；`now < nbf - skew` → not valid yet；
  `iss` 不等 → mismatch；`aud` 支持单值或数组，任一相等即可。
  默认时钟偏移 30 秒，共享密钥至少 32 字节。
- 缺头、scheme 不是 `Bearer`、token 为空 → 一律 `invalid authorization header`，
  不区分原因（避免给探测者信息）。

新增依赖：`jsonwebtoken`、`constant_time_eq`（`sha2` 已在 workspace = 0.11）。

### 2.2 `crates/app-server/src/transport/websocket.rs` 接受策略

- `WebSocketOptions` 把 `token: Option<String>` 换成 `auth: WebsocketAuthPolicy`。
- `converse` 里的 `TokenCheck`（现 `:124`）改为调用 `authorize_upgrade(&headers, &policy)`，
  握手中拒绝时回 `status_code()` 与 `message()`。
- **`?token=` 直接删掉，不做兼容层。** 凭据只从 `Authorization: Bearer` 读，
  与 codex 完全一致。`presented_token`（`:220`）与 `percent_decode`（`:240`）
  一并删除——`percent_decode` 只服务于它。

  理由：这些改动尚未发布，没有外部客户端依赖 `?token=`；
  留一条双通道认证是纯负担，且查询参数里的凭据会进日志与代理记录，本来就不该有。

### 2.2b 客户端同步改到 `Authorization: Bearer`

移除兼容层意味着**本仓库自己的客户端必须同时改**，否则 `plugin-remote` 立刻连不上：

- `crates/plugin-remote/src/connection.rs`：`endpoint_url`（`:276`）不再往 URL 拼
  `?token=`；改由 `request_for`（`:236`）在握手请求里加
  `.header("Authorization", format!("Bearer {token}"))`。
- `urlencode`（`:286`）只被 `endpoint_url` 使用，随之一并删除。
- `RemoteConfig::resolved_token` 保留：它仍是 token 的来源，只是改从头部送出。

**验收**：`plugin-remote` 的既有测试（含 `tests/connection.rs` 与 `tests/reconnect.rs`）
全部通过；测试桩 `tests/support/mod.rs` 需要能读到握手的 `Authorization` 头。

### 2.3 `crates/cli/src/app_server.rs` 参数

- `--bind <ADDR>`，默认 `127.0.0.1:8765`（等价于今天的行为）。
- 新增 `--ws-auth`、`--ws-token-file`、`--ws-token-sha256`、`--ws-shared-secret-file`、
  `--ws-issuer`、`--ws-audience`、`--ws-max-clock-skew-seconds`。
- **拒绝启动**：`is_unauthenticated_non_loopback_listener` 为真时直接报错，
  文案照 codex：「refusing to start non-loopback websocket listener {addr} without auth」。
- 既有 `--token-env` / `--allow-anonymous` 保留为简写，映射到 capability-token 模式；
  `--allow-anonymous` 与 `--bind` 非 loopback 同时出现 → 拒绝。

### 2.4 文档

`site/content/docs/app-server.{mdx,en.mdx}`：

- 认证一节：两种模式、各自参数、拒绝启动的条件。
- 写清凭据只走 `Authorization: Bearer`，URL 里不再接受 token。
- 新增 `## Compatibility [#stability]`，与 `json-events` 对齐：
  加字段/加方法可随时出现；删改在 minor 版本。

**验收**：单测覆盖四种拒绝（缺头、错 token、过期 JWT、iss/aud 不符）与两种通过；
非 loopback 无认证启动失败有测试；**URL 里带 `?token=` 而现在被拒绝**有测试（证明兼容层确实没了）。

---

## 三、阶段 2：跨平台本地 socket 与守护进程

### 3.1 移植 `codex-uds` → `crates/local-socket`

codex 的 `uds` 依赖很轻，可直接照搬结构：

```toml
[target.'cfg(unix)'.dependencies]
libc = "…"

[target.'cfg(windows)'.dependencies]
async-io = "…"
tokio-util = { version = "…", features = ["compat"] }
uds_windows = "…"
windows-sys = { version = "…", features = [
  "Win32_Foundation", "Win32_Security", "Win32_Security_Authorization",
  "Win32_Storage_FileSystem", "Win32_System_Threading",
  "Win32_System_SystemServices", "Win32_Networking_WinSock", "Win32_System_IO",
] }
```

公开面（沿用 codex 的命名，减少移植时的判断）：

```rust
pub struct UnixListener;  // bind(path) / accept() -> UnixStream
pub struct UnixStream;    // connect(path) / AsyncRead + AsyncWrite
pub async fn prepare_private_socket_directory(dir) -> io::Result<()>;
pub async fn is_stale_socket_path(path) -> io::Result<bool>;
#[cfg(windows)] pub fn ensure_non_elevated_peer(&self) -> io::Result<()>;
```

三个必须照抄的安全细节（照抄比重新发明便宜）：

1. **目录权限**：unix `0700` 且 owner 校验；Windows 用受保护的 user-only DACL，
   并且**已存在的目录若 DACL 不对就拒绝**——改权限收不回已经打开的句柄。
2. **Windows 同用户校验**：`ensure_non_elevated_peer`，收发应用数据之前调用。
3. **rendezvous 根目录不依赖 HOME/TMPDIR**：codex 用固定目录
   （`/tmp` 的 canonicalize 结果 + `daemon-{uid}`），这样沙箱能在守护进程启动前就把它隐藏掉。
   本仓库照搬，命名为 `hanafubuki-daemon-{uid}`。

### 3.2 守护进程

新增 `crates/app-server-daemon`，并给 CLI 加子命令：

```
hanafubuki-agent app-server daemon start|stop|restart|status
```

行为：

- `start`：若 `status` 显示已在跑则直接返回；否则拉起 `app-server --transport socket`，
  父进程退出不影响子进程（detach），日志写到数据目录下。
- `stop`：向 socket 发一次关闭请求；不发信号，避免打断正在跑的回合。
- `status`：连 socket 读一次 `initialize`，回 `serverInfo` 与连接数。
- 单实例：启动锁（`install.lock` 同思路）保证两个 `start` 不并发拉起两个进程。
- **闲置退出**（可配置）：见 3.4。默认关闭，需要时在设置里打开。

协议侧不需要新方法——`initialize` 已经承担「你是什么」的回答，只需加一个
`daemon/status` 便利方法（可选，纯增量）。**正在跑的回合不受 `stop` 之外的任何操作影响**，
重连接回语义已在上一版实现并实测。

### 3.3 传输枚举扩展

`AppServerTransport` 增加 `Socket`：

- unix：`$XDG_RUNTIME_DIR`/固定目录下的 `app-server.sock`，`0600`
- windows：同一路径语义（`uds_windows` 把 rendezvous 表示为普通路径）

**验收**：Linux、macOS、Windows 三平台 CI 各自跑一个「起 daemon → 连 socket → 一问一答 → 停」的集成测试；
Windows 额外验证 DACL 不对时拒绝连接。

---

### 3.4 闲置退出：`[appServer]`

守护进程常驻会残留进程，因此提供「闲置 N 分钟且无连接才退出」。

配置键（两个，都在设置中心可改）：

| 键 | 类型 | 默认 | 含义 |
| --- | --- | --- | --- |
| `appServer.idleExitMinutes` | `Integer { minimum: 0 }` | `0` | `0` 表示不自动退出；`N` 表示闲置 N 分钟后退出 |
| `appServer.idleExitWhenNoConnections` | `Boolean` | `true` | 仅在没有连接的条件下才计时退出 |

语义（**关键**：不能误杀正在跑的回合）：

- 「闲置」= **该守护进程没有任何正在进行的回合，且（按 `idleExitWhenNoConnections`）没有连接**。
  有回合在跑时**永不退出**，无论设置多小——这是上一版「断连后回合继续跑」能力的直接延伸。
- 计时的起点是「最后一个回合结束」或「最后一个连接关闭」，取较晚者。
- 退出前再确认一次条件，避免与刚到达的连接竞态。
- `appServer.idleExitMinutes = 0`（默认）时完全不装计时器。

实现要点：

- 判定发生在**进程级**，不在单连接里：`AppServer` 已有进程级的 `Routes`
  （`crates/cli/src/app_server.rs:69`），回合是否在跑从那里读，不新增状态。
- 计时器是一个 `tokio` 任务，条件不满足就重置；退出走与 `stop` 相同的关闭路径。

这两行必须同时出现在 `site/content/docs/config-reference.{mdx,en.mdx}` 的 `## config.toml`
表格里，否则 `cargo xtask check-config-reference` 会失败（它按 `SettingSpec::new` 的字面量核对）。

## 四、阶段 3：官方 SDK

### 4.1 抽象（照 codex 收敛，不暴露 71 个方法）

```ts
const agent = new Agent({ /* url | socket | spawn */ });
const thread = agent.startThread({ cwd, model, permissionMode });
const turn = await thread.run("…");              // 缓冲到回合结束
for await (const ev of thread.runStreamed("…"))  // 流式
const again = agent.resumeThread(thread.id);     // 命中 session/resume
```

**术语差异要正视**：codex 叫 `thread`，本仓库叫 `session`。
SDK 面向第三方，用 `session` 与协议一致，不引入第二套词汇；
`thread` 只作为 codex 用户迁移时的别名。

### 4.2 底层

优先级：socket（同机，阶段 2）→ WebSocket（跨机，阶段 1）→ spawn CLI + `exec --json`（兜底）。
前两者走同一套 JSON-RPC；第三者复用 `exec --json` 的 JSONL 事件，
其兼容性已由 `json-events` 的 `## Compatibility` 承诺。

事件映射：`session.event` 的 `kind` 已是 Rust 枚举 + serde，
直接生成 TS 判别联合（`type: "assistant_text_delta"` 等），
用 `crates/app-server-protocol` 的类型作为**生成源**，不手写第二份。

### 4.3 顺序

1. `sdk/typescript` 先行（宿主是 Tauri 2 + Vue 3，自用即验证）。
2. `sdk/python` 随后：照 codex 的 `sdk/python`，同样薄封装。

**验收**：TS SDK 有自己的测试（真实 daemon 起 socket，跑一轮问答 + 一次 resume）；
发布到 npm 前先只在本仓库内引用，证明可用再发。

---

## 五、阶段 4：远端 Agent 作为模型工具（本次实现，默认关）

把「驱动某个远端会话」包成一个工具，交给模型调用；默认仍走宿主 API，
只有显式打开才有这个工具。

### 5.1 开关

`[pluginOptions.remote]` 新增键 `exposeAsTool`（`Boolean`，默认 `false`）。
它是插件选项，不走 `SettingSpec`，随插件行的 `configSchema` 暴露给设置中心。

### 5.2 工具面

技术上不需要新协议：`plugin-remote` 已能驱动对端（`RemoteAgentService`）。
工具只需三件事，且都有对应方法：

| 工具参数 | 用到的既有方法 |
| --- | --- |
| `sessionId?`（不给就新建） | `create_session` / `resume` |
| `prompt` | `prompt` |
| 结果 | 订阅 `RemoteEvent::SessionEvent`，取最终答案 |

工具交回的是**回合结束后的摘要与最终答案**，不是原始事件流：把几百条事件塞回模型上下文
没有价值。完整事件在宿主侧照常可见（TUI、SDK）。

### 5.3 边界

- 只在 `exposeAsTool = true` 时注册；默认不注册，模型看不见它。
- 工具用的是**本机这条 `remote` 行**配置的端点，不接受任意 URL——
  否则模型能驱动任意主机，超出「本机的另一个 Agent」这个语义。
- 回合进行中不接受第二次调用，返回一条说明而不是排队。

---

## 六、依赖与边界

新增第三方依赖：`jsonwebtoken`、`constant_time_eq`、`uds_windows`、`async-io`、`tokio-util`。
全部登记进根 `[workspace.dependencies]`，成员用 `.workspace = true`。
`about.toml` 要检查这五个的许可证是否已在允许列表内——不在则先接受再加。

不变量：

- 本仓库仍不依赖任何 Hanafubuki crate（`cargo xtask check-dependencies`）。
- `app-server-protocol` 不依赖 transport；传输可插拔、协议只有一套。
- 新 crate 都要 `description`、可发布（除 `xtask`）。

---

## 七、风险

| 风险 | 说明 | 处理 |
| --- | --- | --- |
| 客户端与服务端同时改认证载体 | 只改一端会让 `plugin-remote` 连不上，且 TUI 的远端功能一起失效 | 两部分放同一个提交；`plugin-remote` 的 `tests/connection.rs`、`tests/reconnect.rs` 全部要绿 |
| Windows DACL | 移植最容易出错的地方 | 直接照抄 codex 的 `windows_security.rs` 与 `windows_socket_validation.rs`，不重写 |
| 守护进程孤儿 | 客户端崩溃后 daemon 残留 | `status` 可查、`stop` 可关；不做自动回收，避免误杀用户正在跑的回合 |
| 闲置退出误杀 | 计时竞态下关掉刚有回合的守护进程 | 有回合在跑时永不退出；退出前再确认一次条件；默认 `0` 即关闭 |
| SDK 与协议漂移 | 手写类型会落后 | 类型从 `app-server-protocol` 生成 |

---

## 八、提交划分

每个阶段一个 PR，内部按可验证单元再分提交：

1. `feat(auth)`: 新 crate + websocket 接入（`Authorization: Bearer`）
   + **`plugin-remote` 客户端同步改** + CLI 参数 + 拒绝启动 + 文档
   （服务端与客户端必须在同一个提交里，中间态连不上）
2. `feat(socket)`: 新 crate（unix 先行）→ windows 补齐 → 三平台测试
3. `feat(daemon)`: 守护进程 + `daemon` 子命令 + socket 传输 + `[appServer]` 闲置退出
4. `feat(sdk)`: TS → Python
5. `feat(remote-tool)`: 阶段 4（`exposeAsTool`，默认关）

每步跑：`cargo fmt --all --check`、`RUSTFLAGS="-D warnings" cargo check --workspace
--all-targets --all-features`、`cargo clippy … -D warnings`、`cargo xtask check`、
`cargo test --workspace --all-features`（先 `ulimit -n 65535`）。

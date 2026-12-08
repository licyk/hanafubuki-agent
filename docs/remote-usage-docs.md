# remote 的使用文档：补齐用法，修正三处腐坏

交给主对话执行。范围只有**文档**，不改行为。

## 一、背景

`site/content/docs/remote-control-protocol.{mdx,en.mdx}` 是 remote 的唯一说明页。
它现在有三个问题：

1. **`?token=` 的描述已经过时。** 第 42 行两份文档都写着「连接把 `?token=` 放在 URL 里」，
   而这个机制**已经被删除**（提交 `c14d7e6f`，feat(auth)）。
   现在凭据只走 `Authorization: Bearer`。这条描述会让照着做的人写出连不上的客户端。
2. **`mode` 少一个值。** 文档里的「Access modes」表只有 `direct` / `tunnel` / `relay`，
   而代码支持 `socket`（提交 `08265c3d`）。`config-reference` 的
   `pluginOptions.remote.mode` 行同样只列了三个。
3. **「Keeps reading」的说法与审批的实际实现不符。** 第 46 行（en）写着
   「read loop keeps serving the connection while it does」，
   但那是**提问**的行为（`QuestionAnswerer` 是异步的），
   **审批不是**：`ApprovalDecider::decide` 是同步的，在读循环里直接调用
   （`crates/plugin-remote/src/connection.rs:501`），没有 `tokio::spawn`。
   详细分析与改造方案见 `docs/remote-approvals.md`。

## 二、要补的内容：一份「怎么用」的说明

下面这段是实测过的。可以直接改写进页面。

### 2.1 三种接法

| 场景 | 服务端 | 客户端 `mode` |
| --- | --- | --- |
| 同一台机器 | `hanafubuki-agent daemon start` | `socket`，`url` 是 socket 路径 |
| 跨机器（推荐） | `app-server --bind 127.0.0.1` | `tunnel`，客户端自己起 ssh |
| 跨机器（已有隧道/中继） | 同上，或部署 relay | `direct` |

### 2.2 跨机器的完整步骤

**服务端**（只需监听自己的 loopback）：

```sh
export HANAFUBUKI_TOKEN=<随机串>
hanafubuki-agent app-server \
  --transport websocket \
  --bind 127.0.0.1:8788 \
  --token-env HANAFUBUKI_TOKEN
```

要点：`--bind` 用 loopback。**非 loopback 且没有认证模式时程序拒绝启动**
（`crates/cli/src/app_server.rs` 的 `is_unauthenticated_non_loopback_listener` 分支），
所以不存在「不小心开了公网无认证端口」。

**客户端**（`~/.config/hanafubuki-agent/config.toml`）：

```toml
[pluginOptions.remote]
mode = "tunnel"
url = "ws://127.0.0.1:8788"
token = "<与服务端相同的串>"
cwd = "/root/vllm_server"
provider = "provider-1"
model = "glm-5-turbo"

tunnelHost = "root@192.168.191.33"
tunnelPort = 2222
tunnelRemotePort = 8788
tunnelOptions = ["-F", "/dev/null", "-o", "StrictHostKeyChecking=no"]
```

客户端**自己起 `ssh -N -L`**，不需要手动开隧道。

**跑**：

```sh
hanafubuki-agent remote "任务"      # 一次性
hanafubuki-agent                    # TUI，然后 /remote ws://127.0.0.1:8788
```

### 2.3 实测证据

在 `vllm_server`（192.168.191.33:2222）上按上述启动，本机 `mode = "tunnel"`：

```
对端的 sessions list 里出现该会话
本机的 sessions list 里没有
turn_completed 正常到达
```

即工作确实在远端执行，而非转发。

### 2.4 三个容易踩的坑（应写进文档）

1. **`~/.ssh/config` 的 `LocalForward` / `ControlMaster` 会与插件起的 `-L` 冲突**，
   报 `mux_client_forward: forwarding request failed`。
   解法是 `tunnelOptions = ["-F", "/dev/null", ...]` 忽略 ssh config；
   代价是 config 里的 user/port 不再生效，必须显式写 `tunnelHost`/`tunnelPort`。
2. **`cwd` 必须是对端存在的目录**。
3. **审批默认恒为拒绝**：走 remote 驱动对端时，对端要跑需要审批的命令，
   TUI 不会弹审批框，请求在后台被否决。要跑这类操作，目前只能把对端的
   `permissionMode` 设为 `full_access`，或等 `docs/remote-approvals.md` 的改造。
   这一条**必须写明**，否则人会以为是 bug。

## 三、具体改动清单

### 3.1 `site/content/docs/remote-control-protocol.en.mdx`

- 第 42 行：删掉 `?token=` 的说法，改成
  「the credential rides in the handshake's `Authorization: Bearer` header」。
  后半句关于「必须显式构造请求」的说明**保留**——它仍然成立（只是原因从
  「query 会被丢」变成「要加 Authorization 头」，措辞需要相应调整）。
- 「The endpoint」表的 `mode` 行：加上 `socket`。
- 「Access modes」表：加一行 `socket`。
- 「What the client does → Keeps reading」：把审批与提问分开说，
  审批不保持读循环（在修复完成前按实际行为写）。
- 新增一节「如何在两台机器上跑起来」，内容取自本文第二节。

### 3.2 `site/content/docs/remote-control-protocol.mdx`

与 3.1 逐条对应，中文。

### 3.3 `site/content/docs/config-reference.{mdx,en.mdx}`

- `pluginOptions.remote.mode` 的取值列：加 `socket`。

### 3.4 `docs/remote-approvals.md`

无需改动；它是审批改造的方案，与本文互补。

## 四、验收

文档改动，按 `AGENTS.md` 的规则：不需要跑构建与测试，但要

1. `bun run format:check:site`（两份 mdx 都改，prettier 必须过）。
2. 核对每一处代码引用：改完后 `grep -n "?token=" site/content/docs/` 应为 0 处。
3. 每个新加的标题带显式 `[#id]`，两种语言的 id 相同
   （`i18n-content.test.ts` 会检查）。
4. `cargo xtask check-config-reference` 仍通过（改了 `config-reference` 的表格，
   只要键名不变就不会影响它）。

## 五、不要做的事

- **不要**顺手改审批的代码行为——那是 `docs/remote-approvals.md` 的范围。
  本文只让文档与**当前**代码一致。
- **不要**把 `?token=` 作为「兼容路径」写回来。它已被有意删除
  （提交 `c14d7e6f`，理由：未发布的改动不该留双通道认证）。

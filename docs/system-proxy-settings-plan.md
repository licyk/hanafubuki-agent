# 系统代理识别、设置中心与嵌入接口实施计划

分析基线为 Agent `047075f7` 和 Hanafubuki-dev launcher `fbaae7486`。目标是让用户在设置中心选择代理模式，让实际发起请求的 Agent 识别所在机器的代理，同时让嵌入宿主能通过一次类型化调用更新代理。本文记录待实现设计和验收方法。

## 代码现状

| 入口 | 已有行为与缺口 |
| --- | --- |
| 设置存储 | `AgentProxy` 在 Rust 内部已有 `System / Explicit(String) / Disabled` 三态。磁盘上的 `network.proxy` 把模式和地址编码为同一字符串，默认 `system`。切回系统模式后，原来的手动地址就没有保存位置。[类型与 URL 校验](../crates/config/src/network.rs) · [默认值、读写和注册](../crates/config/src/standalone.rs) |
| 设置中心 | 代理行注册成 `SettingKind::Text`。通用设置中心已经支持 `Choice`、显示标签、键盘和鼠标选中后确认。服务端通过设置目录提供元数据，通过设置写入接口应用变更，CLI 还有自己的按键写入入口。[通用选择器](../crates/tui/src/settings_center/main_page.rs) · [鼠标处理](../crates/tui/src/settings_center/mod.rs) · [设置服务](../crates/agent/src/service/settings/mod.rs) |
| 系统代理 | 模型、网页与更新客户端在系统模式下沿用 reqwest 的 builder。锁定的 reqwest 0.13.5 / hyper-util 0.1.21 会读代理环境变量，启用相应 feature 时还能读 macOS、Windows 的原生设置。Agent 自身缺少 Linux 桌面探测。独立模式在系统模式下给子进程的代理覆盖是空表，因此桌面里设置的代理未必能到达子进程。[模型 HTTP](../crates/model-api/src/http_proxy.rs) · [网页 HTTP](../crates/web-search/src/client.rs) · [子进程环境](../crates/agent/src/standalone/mod.rs) |
| 热更新 | 模型代理、插件配置和 MCP 分别读取宿主端口；MCP 比较策略后更换 HTTP/OAuth 客户端并重连。更新检查另把配置转回字符串，显式更新在配置不可读时回退到系统模式。仅替换某个 HTTP builder 会遗漏其他入口。[插件更新](../crates/agent/src/service/plugins.rs) · [MCP](../crates/agent/src/service/mcp/proxy.rs) · [CLI 更新](../crates/cli/src/update/mod.rs) · [启动更新检查](../crates/cli/src/update_check/mod.rs) |
| 嵌入 | `AgentHostPorts.network` 已接受 `NetworkSettingsPort`，其 `proxy()` 是非阻塞读取接口。宿主现可自行保存策略、更新子进程环境，再调用 `AgentSlot::apply_saved_settings()`。公开接口缺少将这些步骤一起完成的 setter。嵌入配置按现有约定由宿主管理网络。[网络端口](../crates/agent/src/network.rs) · [DesktopAgent](../crates/agent/src/desktop.rs) · [嵌入约定](../site/content/docs/embedding.en.mdx) |

### Launcher 可移植的部分

| 平台 | 参考实现的确切行为 | Agent 的落点 |
| --- | --- | --- |
| Windows | 读当前用户 `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`。只在 `ProxyEnable=1` 时解析 `ProxyServer`，支持单地址和分号分隔的协议表；launcher 取 HTTPS、HTTP、SOCKS、裸地址中的第一个可用值。[Windows 源码](https://github.com/licyk/Hanafubuki-dev/blob/fbaae74869ca391f8b07ebadc4724193c91486d3/launcher/src/platform/windows/system_proxy.rs) | 识别裸地址、协议映射与 SOCKS；保留按目的协议选路及系统的绕过规则，避免单地址选择覆盖已有原生行为。 |
| macOS | `scutil --proxy` 的 HTTP、HTTPS 和 SOCKS 各有 Enable、Proxy、Port。launcher 依次选 HTTPS、HTTP、SOCKS。[macOS 源码](https://github.com/licyk/Hanafubuki-dev/blob/fbaae74869ca391f8b07ebadc4724193c91486d3/launcher/src/platform/macos.rs) | 使用当前用户的系统设置，识别启用标志、IPv6 和仅配置 SOCKS 的情况。区分“供 HTTPS 目的地使用”的 HTTP 代理和代理端点自身使用 TLS。 |
| Linux | 先查 GNOME `gsettings` 的 `org.gnome.system.proxy`。手动模式先读 HTTP，再读 SOCKS。无可用项或命令失败时再读 KDE 的 `~/.config/kioslaverc`，解析 `[Proxy Settings]`、`ProxyType=1`、`httpsProxy/httpProxy/socksProxy`，兼容独立的端口字段。[Linux 源码](https://github.com/licyk/Hanafubuki-dev/blob/fbaae74869ca391f8b07ebadc4724193c91486d3/launcher/src/platform/linux.rs) | 补上 GNOME/KDE 两条路径。KDE 遵循 `XDG_CONFIG_HOME`，默认回到 `~/.config`。分别处理 GNOME 单独配置 HTTPS、桌面绕过列表、缺少桌面会话以及缺少 `gsettings`。 |

Launcher 把桌面提供的 `socks://` 归一化为 `socks5h://`，还会对候选端点进行最多 5 秒的 TCP 连通性探测，失败后改用直连。Agent 计划移植发现和格式归一化。长期运行的 daemon 按配置选路，代理暂时不可达时由实际请求报告连接错误；这样一次短暂故障不会把本应经过代理的模型请求转到直连。PAC/WPAD 在此计划中沿用既有平台能力，验收覆盖静态代理，不能把 PAC URL 当作代理端点。[Launcher 网络决策](https://github.com/licyk/Hanafubuki-dev/blob/fbaae74869ca391f8b07ebadc4724193c91486d3/launcher/src/network/mod.rs) · [地址解析](https://github.com/licyk/Hanafubuki-dev/blob/fbaae74869ca391f8b07ebadc4724193c91486d3/launcher/src/network/proxy.rs)

## 设置与运行行为

| 设置中心条目 | 注册键与默认值 | 操作 |
| --- | --- | --- |
| 代理模式 | `network.proxyMode`，`Choice`，默认 `system` | 顺序为「使用系统代理」「手动代理」「不使用代理」，对应 `system / manual / disabled`。鼠标或 Enter 打开已有选择器。 |
| 手动代理地址 | `network.proxyUrl`，可空文本，默认未设置 | 可以提前填写或更换地址。系统或禁用模式下保留该值，只在手动模式使用。沿用现有 URL 校验和支持的六种 scheme。 |

- 首次选择手动模式且没有有效地址时，接着打开地址编辑器。确认后通过现有批量设置写入原子提交模式和地址；取消则维持原策略。已有地址时立即切换。当前有效模式为手动时，单独清空有效地址应给出字段提示并保留原设置；切离手动后可以清空。CLI 可先写地址再切模式。编辑无效 URL、取消编辑、设置被高优先级覆盖，均应有与现有设置中心一致的反馈。
- 地址可以含认证信息。目录、摘要、普通远程响应、CLI 输出和错误均须遮蔽凭据；编辑器沿用现有受控敏感字段交互，不能把掩码当成新 URL 写回。配置文件仍采用现有保存方式。
- 对已有配置保留读取能力。在**每一层合并之前**，把旧 `network.proxy` 中的 `system`、`disabled`、URL 分别解释成新模式，URL 同时提供该层地址；同层显式新键优先，再按既有用户、profile、可信项目、命令行覆盖顺序合并。打开文件不会迁移写盘。用户显式编辑相关设置时，只在目标层规范化旧键、保留未改的等效值和其他键，防止清空地址后旧 URL 又出现。已部署的 `-c network.proxy=…` 和 CLI 旧键输入走同一转换；目录中只出现两条新设置。坏的持久化字段按现有恢复规则逐字段回退并提示，不能使整段网络或日志设置失效。
- 系统模式在实际消费网络的机器上解析。按目标协议优先采用服务进程环境中的有效 `HTTP_PROXY/HTTPS_PROXY`、接着 `ALL_PROXY`，沿用大小写、`NO_PROXY` 和现有 CGI 处理；环境未指定的路由再补桌面设置。匹配绕过项时直连；无环境、无桌面设置时直连。手动和禁用模式都跳过系统探测。手动模式继续遵守各消费者已有的 loopback 例外；禁用模式显式关闭 HTTP 自动代理并移除相应子进程变量。系统模式的免代理列表与按协议映射要传播到实际请求，不能把所有结果压成一个 `Proxy::all`。
- 在 Agent 启动、应用网络设置或宿主主动刷新系统模式时取得有效策略，供 HTTP 和子进程环境复用；请求热路径不运行桌面命令。系统仍为 `system` 而桌面地址或绕过列表变化时，要按**实际路由变化**更新客户端。子进程仅补充桌面提供的适用变量；继承/显式环境优先级、MCP stdio 的环境选择规则仍可预测。清除上一个策略生成的覆盖时只清理代理相关项，保留宿主其他环境覆盖。全程不改进程级环境变量。
- 远程 TUI 通过现有 app-server 读取服务端目录、保存服务端配置。模型、MCP 和命令使用 daemon 机器的设置。`hanafubuki-agent update` 等修改本地安装的操作使用该 CLI 所在机器的策略，客户端到 daemon 的连接仍遵循自己的传输约定。

## 实施顺序与独立提交

1. **拆分配置并打通两种写入入口。** 在 config 的网络类型、standalone section、分层读取和 patch 中实现模式与备用地址。复用 `AgentProxy` 表达当前选择，备用地址只留在配置中。覆盖现有 `config get/set`、设置中心的清除操作、`-c`、profile、可信项目、批量写入及遮蔽。用旧 URL 加高层新模式，以及低层新模式加高层旧 URL，证明转换顺序正确。[配置层](../crates/config/src/layers.rs) · [按键写入](../crates/config/src/keys.rs) · [CLI 展示](../crates/cli/src/config.rs)
2. **建立共享系统识别入口。** 纯路由数据包含按协议地址、兜底地址与绕过信息。把解析与系统读取分开，优先复用当前原生/环境匹配实现；补齐 launcher 覆盖的格式和 Linux 桌面来源。Agent facade 与本地更新入口共用发现逻辑，底层 HTTP crate 只消费策略。Unix 命令通过本项目的 ExecutorManager 在阻塞工作线程限时运行，Windows 从当前用户读取。无配置是正常结果，诊断只写来源与原因。保持仓库单向依赖，使用本项目的路径与进程设施。[架构约定](../site/content/docs/architecture.en.mdx)
3. **让所有既有代理消费者使用同一有效策略。** 逐个接入 Provider 请求和模型列表、models.dev、网页搜索/抓取与重定向、MCP HTTP/OAuth、MCP stdio、终端和命令、通过 git 等子进程下载的插件包，以及更新检查与下载。已有连接和在途模型流继续完成，新请求和下一回合使用新设置；有效策略不变就复用已有客户端，变化后按既有流程重连 MCP。保持公共网页目标校验、受控浏览器以及 `webFetchResolveThroughProxy` 的既有边界；选中系统代理不能被误认为用户选择了显式手动代理。独立更新命令即使没有运行中的 Agent，也能解析系统策略。[消费者清单](../site/content/docs/network-logging.en.mdx) · [MCP 客户端](../crates/mcp/src/client_adapter.rs) · [网页抓取](../crates/web-search/src/fetch/direct.rs)
4. **完成设置中心交互。** 由服务端目录驱动两个条目、顺序、默认值与当前值；复用通用选择器和地址编辑器。只为“首次启用手动并补地址”接入联动提交。覆盖键盘、鼠标、Esc、重复打开、已保存地址重用、远程重连及写入失败。验证服务端文件变动及下一次请求的实际路由。
5. **提供可直接使用的嵌入 API。** 建议在嵌入门面 `DesktopAgent` 提供 `set_proxy(&self, proxy: AgentProxy) -> Result<(), String>`，并提供其配套的可读网络端口供 `AgentHostPorts.network` 安装。两者指向该实例的同一策略状态。宿主可在 start 前设初值，也可运行中调用一次切换；校验成功后更新期望值，调度已有重配置并同步后续子进程覆盖。返回成功代表设置已接收，MCP 的连接结果仍走现有状态反馈。关停期间设置的值供下次 start 使用，重新构造时沿用宿主选择。`NetworkSettingsPort` 的自定义实现继续可用；同一实例选定一个设置来源。宿主负责跨进程持久化，嵌入 setter 不写 standalone TOML。提供一个可编译的宿主示例，演示启动前设置、运行时禁用及切回系统，不要求宿主另外拼代理变量或手动通知第二次。[门面](../crates/agent/src/desktop.rs) · [现有通知入口](../crates/agent/src/slot/mod.rs)
6. **复核、实测和正式文档。** 按下列矩阵验收后，把配置示例、系统优先级、作用范围、旧配置读取和嵌入示例写进中英文 network-logging、configuration、config-layers、config-reference、embedding 与相关终端/CLI 页面。检查所有旧键引用，区分兼容说明与新示例。完成全量测试后移除本文。

## 验收矩阵

| 场景 | 可复核的证据 |
| --- | --- |
| 平台识别 | 固定输入覆盖 Windows 启停、裸地址、分协议、SOCKS 与例外；macOS 启停、协议和端口；GNOME、KDE、纯环境、空桌面、坏的单项、IPv6。三平台分别运行适用的真实读取入口；平台缺席时记录缺口，解析 fixture 与原生实测分别报告。 |
| 三种模式的实际网络 | 用本地目标服务和能记录请求的代理，隔离环境跑 HTTP 与 HTTPS，分别断言代理或目标收到请求。验证按协议覆盖、绕过、系统无配置、禁用覆盖环境，以及配置了不可达代理时请求失败。模型请求、MCP HTTP、OAuth 和网页访问沿正常入口检查。 |
| 进程与热更新 | 用实际子进程回读无凭据的测试变量；覆盖 MCP stdio 环境筛选、桌面代理补充、显式覆盖、禁用清除及宿主无关变量保留。切换前后的模型回合和 MCP 请求走预期路径；重复应用相同策略不重复重连。 |
| 设置与远程所有权 | 全新目录默认系统模式，真实 TUI 点击选择并用键盘完成和取消。保存两个键后重开；旧配置与分层覆盖读写一致。让客户端与服务端拥有不同的代理，观察命中服务端代理以及被写入的配置目录。检查带凭据地址在普通显示和错误中均已遮蔽。 |
| 嵌入 | 真实宿主仅调用 setter，覆盖启动前、运行中、停止再启动和两个实例策略互不干扰。一次无效地址不能改变上次生效策略。抽查 HTTP 请求、MCP 重配置和带其他宿主覆盖的子进程。 |
| 仓库验证 | 运行 `cargo fmt --all --check`、`RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features`、工作区全特性 Clippy 并拒绝警告、`cargo xtask check`、`cargo test --workspace --all-features`。正式站点改动另跑 Bun 的格式、类型、测试和带部署前缀的构建。 |

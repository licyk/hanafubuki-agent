# 设置注册表的三处缺口（实施计划）

基线提交 `0d6ecc5d`。本计划处理一次审计发现的三处缺口：从 `0e3fa147` 到
`HEAD` 这批工作新增的设置项，并非每一项都接入了统一设置注册表。

## 背景：这里说的「注册表」有两条链路

**链路一，配置叶子项。** `crates/config/src` 里每个 `SettingSpec::new("键", …)`
声明一项设置，`config_sections()` 把它们汇总成设置中心的各个 section。已有两道
守门：

- `crates/config/tests/settings/sections.rs:61`
  `every_leaf_of_the_defaults_has_exactly_one_spec_and_every_spec_names_a_leaf`
  断言「默认值的每个叶子 ↔ 恰好一个 spec」双向成立。
- `cargo xtask check-config-reference`（`xtask/src/config_reference.rs`）断言每个
  spec 的 key 在 `site/content/docs/config-reference{,.en}.mdx` 的 `## config.toml`
  表格里有对应行。

**链路二，插件行的 option。** 每个插件行的 `PluginOptionSchema` 在
`crates/agent/src/host/descriptors.rs` 里构造。设置中心把每行渲染成 Plugins 标签页
的一个 section；`config set pluginOptions.<row>.<key>` 与设置中心的写入都按这份
schema 严格校验（`crates/config/src/plugin_options.rs` 的 `checked_patch`）。

**这两条链路都没有守门测试。** 链路一的两道守门只覆盖 `AgentSettings` /
`AgentStandaloneSettings` 的叶子，不覆盖插件行的 option；也不覆盖
`providers.toml` 的逐模型键。这是下面三处缺口能同时存在的原因。

## 一、`remote` 行缺 2 个 option（配置无法写入）

`crates/plugin-remote/src/config.rs:84-85` 的 `RemoteConfig` 声明了
`reasoning_effort: Option<String>` 与 `max_tokens: Option<u64>`，`connection.rs:146-147`
把它们送进 `initialize`。但 `descriptors.rs:167` 的 `remote_option_schema()` 里没有
这两个键的 spec。

实测（隔离 `HANAFUBUKI_AGENT_HOME`）：

```console
$ hanafubuki-agent config set pluginOptions.remote.reasoningEffort high
error: the plugin remote has no option `reasoningEffort`     # 退出码 1
$ hanafubuki-agent config set pluginOptions.remote.maxTokens 4096
error: the plugin remote has no option `maxTokens`           # 退出码 1
```

手写进 `config.toml` 仍然生效（`config get pluginOptions.remote` 能读回
`reasoningEffort`/`maxTokens`，`RemoteConfig` 的 serde 容错把它们读进结构体、再进
`initialize`），但设置中心看不到、`config set` 写不进；而且
`PluginOptionsSettings::resolve`（`crates/config/src/plugin_options.rs`）会把文件里
schema 没有的键归为「该插件没有的 option」，经 `AgentPlugins::option_issues` →
`config_layer_warnings` 进启动警告——**能用、却被警告成错的**，这是最容易误导人的
状态。而 `site/content/docs/remote-control-protocol{,.en}.mdx:48` 的 `initialize`
参数表把 `reasoningEffort?`、`maxTokens?` 列为可选参数，等于**文档承诺了、注册表
没兑现**。

### 改法

`crates/agent/src/host/descriptors.rs` 的 `remote_option_schema()` 里补两个 spec，
放在 `approvalRequests` 之后（与 `RemoteConfig` 的字段顺序一致）：

```rust
SettingSpec {
    summary: "The reasoning effort the peer is asked to run with".to_string(),
    reasoning_effort: true,
    default: Some(SettingValue::Null),
    ..SettingSpec::new(
        "reasoningEffort",
        "Reasoning effort",
        SettingKind::Text {
            maximum_chars: Some(64),
            secret: false,
            nullable: true,
        },
    )
},
SettingSpec {
    summary: "The largest output the peer is asked for; unset leaves it to the peer".to_string(),
    default: Some(SettingValue::Null),
    ..SettingSpec::new(
        "maxTokens",
        "Maximum output",
        SettingKind::Integer {
            minimum: Some(1),
            maximum: None,
        },
    )
},
```

三点约束：

- `reasoning_effort: true` 让 `SettingSpec::read`（`crates/foundation/src/settings/read.rs:29-34`）
  用 `ModelReasoningEffort::parse` 校验，与 `advisor` 行的 `reasoningEffort`/`executorEffort`
  一致（`crates/agent/src/plugins/advisor/options.rs` 的 `spec.reasoning_effort = matches!(…)`）。
  不要用 `SettingKind::ChoiceOrText`：本行的行描述符无法访问模型目录，已知档位取自
  `crates/config/src/providers/*` 里各模型自己的配置，`Text` + `reasoning_effort` 才是
  与 `RemoteConfig.reasoning_effort: Option<String>` 对齐的最小写法。
- 两个 spec 都要有 `default`：`AgentPluginDescriptor` 的
  `every_option_of_a_descriptor_has_a_default_its_schema_accepts`
  （`crates/agent/src/host/descriptors/tests.rs:27`）要求每项都有默认值且能通过自己的
  `check`。`SettingValue::Null` 是 `nullable: true` / `Integer` 在默认值为 `Null` 时的
  可写值（`read.rs:40-44`、`read.rs:91`）。
- `Integer` 的 `nullable` 由 `default == Some(SettingValue::Null)` 表达，不要再加别的
  标志位。

### 文档

`site/content/docs/remote-control-protocol.mdx` 与其 `.en.mdx` 的
`initialize` 参数表已列出 `reasoningEffort?` / `maxTokens?`，只需在
「Three modes, one connection」/「三种模式，一条连接」那一段之后补一句：这两项
同样由 `[pluginOptions.remote]` 的 `reasoningEffort`、`maxTokens` 设置，或写在
`config.toml` 里由分层解析。**两语言同改。**

### 验收

```console
$ HANAFUBUKI_AGENT_HOME=/tmp/probe hanafubuki-agent config set pluginOptions.remote.reasoningEffort high
$ HANAFUBUKI_AGENT_HOME=/tmp/probe hanafubuki-agent config set pluginOptions.remote.maxTokens 4096
$ HANAFUBUKI_AGENT_HOME=/tmp/probe hanafubuki-agent config get pluginOptions.remote
maxTokens = 4096
reasoningEffort = "high"
```

再加一条测试：`crates/agent/src/host/descriptors/tests.rs` 断言 `remote` 行的
schema 覆盖 `RemoteConfig` 的每个字段（见第四节）。

## 二、`bytesPerToken` 写回时被改名，重读即丢（数据完整性 bug，优先修）

`crates/config/src/providers/models.rs:28` 的字段是 `bytes_per_token_millis`，结构体
带 `#[serde(rename_all = "camelCase")]`（`:17`），因此**序列化成 `bytesPerTokenMillis`**；
而读取用的是 `:115` 的 `entry.read_checked("bytesPerToken", …)`，文档
（`site/content/docs/providers-models.en.mdx:244` 的逐模型表、两语言
`config-reference{,.en}.mdx:369` 的逐模型表）都写 `bytesPerToken`。

实测（临时测试，随后已撤销）：

```text
PROBE read  bytes_per_token_millis = Some(3200)
PROBE written file: bytesPerTokenMillis = 3200
PROBE reopened bytes_per_token_millis = None      # 重读即丢
```

任何一次 `providers.toml` 写入（改 Provider 名、加模型、设置中心保存）都会把
`bytesPerToken` 改名成 `bytesPerTokenMillis`，而下一次读取认不出来于是丢弃；因为
「未知键保留」策略它连警告都不报。这违反 `AGENTS.md` 的
「a format may change, but its reader never deletes user data」。

### 改法

给字段加显式 `rename`，让读写同名：

```rust
    /// The bytes of UTF-8 one token is estimated at … `"bytesPerToken": 3200`
    /// is 3.2 bytes to a token.
    #[serde(
        default,
        rename = "bytesPerToken",
        skip_serializing_if = "Option::is_none"
    )]
    pub bytes_per_token_millis: Option<u64>,
```

**不要**改成 `pub bytes_per_token`：`model-api` 的 `ModelMetadata` 也用
`rename = "bytesPerToken"`（`crates/model-api/src/model_metadata.rs:23`），而这里
字段名带 `_millis` 是在说明单位；改字段名会让 `crates/config/src/store/tests.rs:686,697`
等处的构造器全都要动，而 `rename` 已经足够。字符串字面量与
`entry.read_checked("bytesPerToken", …)` 保持同一个字符串，改完核对两处一致。

### 回归测试

在 `crates/config/src/store/tests.rs` 的
`per_model_overrides_read_field_by_field_and_survive_a_write`（`:643`）里加一项：夹具的
`[providers.models."…"]` 表写上 `bytesPerToken = 3200`，断言读到的
`bytes_per_token_millis == Some(3200)`、`mutate_providers` 之后**重开文件仍为
`Some(3200)`**、且 `recoveries()` 干净。这个测试在修之前必须是红的（把
`expected` 里的 `bytes_per_token_millis` 从 `None` 改成 `Some(3200)` 就会先红）。

## 三、`toolEncoding` 与 `bytesPerToken` 不在「Model overrides」集合

设置中心 Model 标签页的 **Model overrides** 集合由
`crates/agent/src/service/settings/provider_models.rs:24` 的 `fields()` 定义，只有四项。
临时测试打印真实目录：

```text
PROBE providerModels fields: ["contextWindowTokens", "maxOutputTokens", "imageInput", "reasoningEfforts"]
```

`record.rs:80` 的 `merged()` 对不在 `fields` 里的键直接报
`` `{key}` is not a field of this record ``。所以 `toolEncoding` 与 `bytesPerToken`
**无法**从设置中心设置。而 `site/content/docs/providers-models.en.mdx:248` 明写
「They are also edited in the settings center's Model tab, **Model overrides**」，
对这两键不成立。

### 改法

`fields()` 补两项，放在 `reasoningEfforts` 之后：

```rust
SettingSpec {
    summary: "How many bytes of UTF-8 one token takes, in thousandths".into(),
    ..SettingSpec::new(
        "bytesPerToken",
        "Bytes per token",
        SettingKind::Integer {
            minimum: Some(1),
            maximum: None,
        },
    )
},
SettingSpec {
    summary: "The tool kinds the endpoint's decoder takes".into(),
    ..SettingSpec::new(
        "toolEncoding",
        "Tool encoding",
        SettingKind::Choice {
            values: vec![
                SettingChoice::new("native", "Native"),
                SettingChoice::new("functions", "Functions only"),
            ],
        },
    )
},
```

要点：

- `bytesPerToken` 的 key 必须是 **`bytesPerToken`**（与第 2 项修好后的 serde 名一致），
  否则 `record_of` 的 `at()` 在序列化后的记录里找不到它。
- `toolEncoding` 的取值来自 `AgentModelToolEncoding` 的 `#[serde(rename_all = "snake_case")]`
  （`crates/config/src/providers/models.rs:43`），即 `"native"` / `"functions"`；不要写
  camelCase，否则 `merged()` 反序列化会失败。
- 这两项都可空：不设时结构体是 `None`，`record_of` 会跳过 `null`，`merged` 里
  `Value::Null` 会原样写回 `null` 从而复位为 `None`（`record.rs:91-94`）。不需要额外
  的 `nullable` 标志。

### 验收

`crates/agent/src/tests/settings_collections.rs` 的
`a_models_overrides_are_added_saved_and_deleted_at_the_revision`（`:608`）扩展：
`add` 时带上 `{"bytesPerToken": 3200, "toolEncoding": "functions"}`，断言
`overrides.bytes_per_token_millis == Some(3200)`、
`overrides.tool_encoding == Some(AgentModelToolEncoding::Functions)`，再用 `null`
保存一次断言两项都回到 `None`。

### 文档

`site/content/docs/providers-models.en.mdx:240` 起的逐模型表只列了 5 个键
（`contextWindowTokens`、`maxOutputTokens`、`bytesPerToken`、`imageInput`、
`reasoningEfforts`），**缺 `toolEncoding`**；该表上方的 TOML 示例（`:226` 起）同样
没有。中文页 `providers-models.mdx` 与它同构，要一起改。

补的内容：示例里加一段 `[providers.models."…"]` 带 `toolEncoding = "functions"`，
表格加一行 —— `toolEncoding` / `"native"`、`"functions"` / 端点解码器接受的工具种类，
`"functions"` 让 `apply_patch` 以 JSON 函数下发、不规划原生 namespace / 工具搜索 /
托管联网搜索；不设时按协议、再按被拒后学到的（链到
`/docs/internals#…` 的 tool-encoding 一节，与 `config-reference` 的口径一致）。

这一项与第 3 项的**代码**改动是同一件事的两半：注册表有了 spec，文档表格也得有行，
否则用户仍然不知道这个键存在。

## 四、加守门测试（防止再发生）

三处缺口都是「结构体有字段、注册表没有对应项」。两类守门各一条：

**（1）插件行 schema 覆盖其配置结构体。** 放在
`crates/agent/src/host/descriptors/tests.rs`。对 `remote`、`execution`、`subagents`
等有 `Deserialize` 配置结构体的行，断言结构体的每个 `camelCase` 字段名都能在
`descriptor.options` 里找到同名 spec。可行的做法是让每个插件 crate 导出一个
`*_option_keys()`（或让 schema 构造函数自己暴露 key 列表），因为
`hanafubuki-agent` 无法反射 `Deserialize` 的字段。**不做通用反射**：那会引入
`serde_json` 默认值探测，与 AGENTS.md「不要为假设的场景加复杂度」冲突。

最小可落地版本：在 `crates/plugin-remote` 的 `config.rs`（或
`crates/plugin-remote/src/lib.rs`）加一个 `pub const REMOTE_CONFIG_KEYS: &[&str]`，
在 `descriptors/tests.rs` 断言它就是 `remote` 行 schema 的 key 集合。其余行按同样
方式各自加，**不要**一次性给所有行加——只给已经有配置结构体、且真会被
`options_value()` 反序列化的行加（`remote`、`execution`、`subagents`、`advisor`、
`web`、`workspace-fs`）。

**（2）逐模型键覆盖 `AgentModelOverrideSettings`。** 放在
`crates/agent/src/tests/settings_collections.rs`。用
`serde_json::to_value(AgentModelOverrideSettings { 每项都设成非默认, .. })` 得到
所有键名，断言每个键都在 `collection(&catalog, "providerModels").record` 的 key 集合里。
配合第 2 项的回归测试，这两条能同时挡住「新增字段忘了接注册表」和「serde 名不一致」。

## 五、待决定：`instructions` 的分组

`instructions` / `instructionsFile` 现在挂在
`crates/config/src/standalone.rs:115` 的 `network_section()` 里
（`SettingsGroup::Network`，section id `network`，标题 “Network and logging”）。
注册表层面接入了，但「系统提示词」落在「网络与日志」下，设置中心里语义错位。

**默认做法**（不必再问）：新增一个独立 section
`standalone::instructions_section()`，`id = "instructions"`，`SettingsGroup::General`，
标题 “Instructions”，`order` 排在 `general` 之后、`network` 之前；把两项 spec 搬过去。
`cargo xtask check-config-reference` 只按 key 找行，搬家不影响它；`config get`/
`config set` 的 key 也不变（顶层键与 section 分组无关），所以这只是呈现层的调整。

如果你认为它们和宿主注入的 `AgentHostInstructions` 属于同一件事，也可以留在
`network`——那就什么都不做，并在本文件末尾补一行「保持现状」。**不要**默认去改
`AgentStandaloneSettings` 的可见性：`instructions` 只在 `standalone_sections()` 里，
宿主配置读不到，这对「系统提示词只由 standalone 配置提供」是合适的。

## 六、提交与验证

按「每完成一部分就提交推送」推进，建议拆四个提交：

1. `fix(config): keep a model's bytesPerToken as it was written` —— 第 2 项 + 回归测试。
   （数据完整性，先修。）
2. `feat(remote): let the row configure the peer's effort and output limit` —— 第 1 项
   + schema 覆盖测试 + 双语协议页。
3. `feat(settings): edit a model's tool encoding and bytes per token` —— 第 3 项 +
   集合测试。
4. `test(settings): keep a row's schema and its records covering every field` —— 第 4 项。

第 5 项（`instructions` 分组）独立成一个 `refactor(config): give the instructions a
section of their own`，或按上面的说明跳过。

每个提交前跑：

```console
ulimit -n 65536
cargo fmt --all --check
RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo xtask check
cargo test --workspace --all-features
```

改到站点文档时另跑 `bun run format:check:site`、`bun run site:check`、
`bun run site:test`。**反向验证**：每处修复都要先把断言写成会红的形式跑一次，确认
测试真的在守；不接受「声称通过」。

## 七、已知的相邻问题（本计划不处理）

- facade 的 `remote` 行用 `remote_plugin_rejecting()`（`crates/agent/src/host/manifest.rs:158`），
  从设置页无法授权审批。
- relay 未做每 IP 限流（倾向交给反向代理）。
- `QueryCompleted` 事件无 `request_id`（上游载荷本身没有）。
- 远端插件尚未做成「工具」暴露给模型（当初定为可选，默认宿主 API）。

## 八、交接给主 agent

**起点。** 分支 `main`，干净，基线 `0d6ecc5d`。本文件是唯一的新增文件；写它之前
做审计用的临时测试与写入全部撤销，`git status` 应当只有 `?? docs/`。

**先做哪个。** 按第六节的顺序，第 2 项（`bytesPerToken` 丢值）优先——它是唯一会
**破坏用户已有数据**的一处，其余三处只是「不可配置 / 不可见」。

**已经替你验过的，不要再验：**

- `remote` 缺两个 option：`config set pluginOptions.remote.{reasoningEffort,maxTokens}`
  各返回退出码 1 和 `error: the plugin remote has no option …`。
- `bytesPerToken` 丢值：读得到 `Some(3200)`，写回变成 `bytesPerTokenMillis = 3200`，
  重开得到 `None`。
- `providerModels` 集合实际只有 4 个字段。
- 第一节给出的两个 spec 用 `SettingSpec::check` 实测通过：
  `Text{nullable}` + `default: Null` → `Ok(Null)`；
  `Integer{min:1,max:None}` + `default: Null` → `null` 得 `Ok(Null)`、`4096` 得
  `Ok(Integer(4096))`。

**需要你判断的两处：**

1. 第五节 `instructions` 的分组——按「默认做法」建独立 section，或按说明保留现状
   并在本文件末尾记一行。这是纯呈现层决定，两种都不会让测试红。
2. 第四节守门测试的落法——最小可在 `plugin-remote` 加
   `pub const REMOTE_CONFIG_KEYS`，也可以是别的等价物。**不要**为了这一条引入通用
   反射。只覆盖真会被 `options_value()` 反序列化的那些行。

**不要碰的：** 第七节的四项相邻问题；`AgentStandaloneSettings` 的可见性；
`crates/config/src/providers/models.rs` 的字段名（用 `rename`，别改名）。

**收尾。** 全部完成并推送后删掉本文件（`AGENTS.md`：`docs/` 下的临时计划在事务
完成后移除），提交信息用 `docs: drop the completed plan`，与 `f7161759` 同例。

## 附：本次审计核对过的其余新增项

以下都已正确接入，无需改动，留档以免重复核对：

| 新增项 | 注册位置 |
| --- | --- |
| `tui.resumeCwd` | `crates/config/src/tui.rs`（链路一，`tui` section） |
| `instructions`、`instructionsFile` | `crates/config/src/standalone.rs:169,186`（链路一，分组见第五节） |
| `remote` 的 `mode`、`tunnelHost`、`tunnelSsh`、`tunnelUser`、`tunnelPort`、`tunnelIdentityFile`、`tunnelRemotePort`、`tunnelLocalPort`、`tunnelOptions`、`tunnelProbeTimeoutSeconds`、`tunnelIdleStopSeconds` | `descriptors.rs` 的 `tunnel_options()`（11 项） |
| `remote` 的 `url`、`token`、`cwd`、`provider`、`model`、`approvalRequests`、`userQuestions`、`requestTimeoutSeconds`、`reconnectDelaySeconds` | `descriptors.rs` 的 `remote_option_schema()` |
| `execution` 的 `environmentInherit`、`environmentIgnoreDefaultExcludes`、`environmentExclude`、`environmentIncludeOnly`、`environmentSet`、`shellUseProfile`、`shellSnapshot` | `descriptors.rs` 的 `execution_environment_options()` |
| `advisor` 的 30 个 option | `crates/agent/src/plugins/advisor/options.rs`，与 `AdvisorOptions` 字段一一对应（已核对无差集） |
| `providerModels` 的 `contextWindowTokens`、`maxOutputTokens`、`imageInput`、`reasoningEfforts` | `provider_models.rs`（`bytesPerToken`/`toolEncoding` 除外，见第三节） |

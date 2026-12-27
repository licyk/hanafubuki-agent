import { useI18n } from "fumadocs-ui/contexts/i18n";

import { DEFAULT_LOCALE, isLocale, type Locale } from "@/lib/i18n";

const zhCN = {
  nav: {
    label: "网站导航",
    home: "首页",
    features: "特性",
    download: "下载",
    docs: "文档",
    search: "搜索文档",
    language: "Switch to English",
    close: "关闭菜单",
  },
  theme: {
    hint: "点击切换主题",
    modes: { system: "主题：跟随系统", light: "主题：浅色", dark: "主题：深色" },
  },
  docs: {
    comments: "评论",
  },
  install: {
    copy: "复制命令",
    copied: "已复制",
    copyFailed: "复制失败，请手动复制",
    platform: "安装平台",
    platforms: { windows: "Windows", macos: "macOS", linux: "Linux" },
    choose: "选择要安装的平台，即可查看安装命令。",
    hint: "在终端中运行命令。已安装？再次运行即可更新。",
  },
  download: {
    title: "下载 Hanafubuki Agent",
    heading: "下载与安装",
    description: "选择适合你的安装方式，开始使用终端里的 Agent。",
    methods: "安装方式",
    scripts: "一键安装",
    binaries: "预编译程序",
    source: "从源码安装",
    scriptDescription: "自动选择当前系统和架构，下载最新稳定版、校验 SHA-256，并配置用户 PATH。",
    shellNote:
      "install.sh 需要 Bash 和 curl，也支持 Windows 的 Git Bash / MSYS2。PowerShell 脚本支持 Windows PowerShell 5.1 和 PowerShell 7。",
    options: "指定版本、安装目录与卸载方法",
    binaryDescription:
      "无需 Rust 环境。下载与你的系统和处理器对应的压缩包，解压后运行 hanafubuki-agent。",
    get: "下载",
    loading: "正在获取最新稳定版…",
    error: "暂时无法获取版本信息，请重试或前往 GitHub Releases 下载。",
    unavailable: "当前没有可用的稳定版文件，请前往 GitHub Releases 查看。",
    retry: "重试",
    releases: "所有版本 · GitHub Releases",
    platformNote:
      "Linux 需要 glibc 2.35 或更新版本。目前不提供 32 位或 musl 预编译包。SHA-256 链接提供对应压缩包的校验文件。",
    cargo: "通过 Cargo 安装",
    cargoDescription: "已有 Rust 工具链？需要 Rust 1.99 或更新版本，Cargo 将在本机编译最新发布版。",
    sourceDescription: "获取 main 分支的最新代码并在本机编译。需要 Git 与 Rust 1.99 或更新版本。",
    update:
      "安装后，可运行 hanafubuki-agent update 更新预编译程序；Cargo 用户重新运行安装命令即可。更新会保留配置与对话。",
    start: "快速开始",
    guide: "完整安装文档",
  },
  home: {
    title: "hanafubuki-agent — 终端里的编程与运维 Agent",
    description:
      "终端里的 AI 编程与运维助手。读懂代码、修改文件、运行命令，也能嵌入你的 Rust 应用。",
    installation: "下载与安装",
    quickStart: "快速开始",
    scroll: "向下探索",
    pause: "暂停动画",
    play: "播放动画",
    back: "回到开头",
    sections: "章节导航",
    chapters: {
      overview: "概览",
      terminal: "终端交互",
      agents: "多代理协作",
      sessions: "会话恢复",
      integrate: "扩展与嵌入",
      install: "安装",
    },
    terminal: {
      title: ["从一句话", "到一份补丁"],
      body: "在终端描述遇到的问题。Agent 会查找相关代码、展示修改差异，再运行测试。哪些操作需要先征得同意，由你设定。",
      guide: "终端操作",
      permissions: "权限与审批",
      prompt: "修复空列表报错，运行测试。",
      result: "全部测试通过",
    },
    agents: {
      title: ["多个代理", "各有分工"],
      body: "让一个子代理追踪调用路径，另一个核对测试覆盖。你可以为每个角色指定模型、指令和工具范围，主代理负责汇总结果。",
      guide: "配置角色",
      lead: "主代理",
      read: "追踪调用",
      review: "检查测试",
    },
    sessions: {
      title: ["关掉终端", "任务还在继续"],
      body: "默认的后台服务会继续处理已接收的任务。重新打开终端，用一行命令接回上次会话，查看进度和结果。",
      guide: "恢复会话",
      remote: "远程连接",
      start: "开始运行测试",
      leave: "终端断开",
      done: "测试完成",
      return: "重新连接",
    },
    integrate: {
      title: ["接入你的工具", "嵌入你的应用"],
      body: "用 MCP 连接服务，用 Skills 复用工作流程。通过 exec\u00a0--json 将事件流交给 CI，或把同一套运行时嵌入 Rust 应用。",
      tools: "连接 MCP",
      scripts: "脚本自动化",
      embed: "嵌入指南",
    },
    install: {
      title: "从一行命令开始",
      options: "更多下载方式",
    },
  },
} as const;

type TranslationShape<T> = T extends string
  ? string
  : T extends readonly unknown[]
    ? { readonly [K in keyof T]: TranslationShape<T[K]> }
    : T extends object
      ? { readonly [K in keyof T]: TranslationShape<T[K]> }
      : T;

export type SiteCopy = TranslationShape<typeof zhCN>;

const en = {
  nav: {
    label: "Site navigation",
    home: "Home",
    features: "Features",
    download: "Download",
    docs: "Docs",
    search: "Search docs",
    language: "切换至简体中文",
    close: "Close menu",
  },
  theme: {
    hint: "Click to switch theme",
    modes: { system: "Theme: follow system", light: "Theme: light", dark: "Theme: dark" },
  },
  docs: {
    comments: "Comments",
  },
  install: {
    copy: "Copy command",
    copied: "Copied",
    copyFailed: "Copy failed; select the command manually",
    platform: "Install platform",
    platforms: { windows: "Windows", macos: "macOS", linux: "Linux" },
    choose: "Choose the platform you want to install on to see its command.",
    hint: "Run this command in your terminal. Run it again to update an existing installation.",
  },
  download: {
    title: "Download Hanafubuki Agent",
    heading: "Download & install",
    description: "Choose an installation method and get started with the agent in your terminal.",
    methods: "Installation methods",
    scripts: "One-command install",
    binaries: "Prebuilt binaries",
    source: "Install from source",
    scriptDescription:
      "Detect your system and architecture, download the latest stable release, verify SHA-256, and configure your user PATH.",
    shellNote:
      "install.sh requires Bash and curl, and also supports Git Bash / MSYS2 on Windows. The PowerShell script supports Windows PowerShell 5.1 and PowerShell 7.",
    options: "Choose a version or directory, and uninstall",
    binaryDescription:
      "No Rust toolchain needed. Download the archive for your system and processor, extract it, then run hanafubuki-agent.",
    get: "Download",
    loading: "Fetching the latest stable release…",
    error:
      "Release information is temporarily unavailable. Retry or download from GitHub Releases.",
    unavailable: "No stable release files are available here yet. Check GitHub Releases.",
    retry: "Retry",
    releases: "All versions · GitHub Releases",
    platformNote:
      "Linux requires glibc 2.35 or newer. No 32-bit or musl binaries are provided. Each SHA-256 link downloads the archive’s checksum file.",
    cargo: "Install with Cargo",
    cargoDescription:
      "Already have a Rust toolchain? Rust 1.99 or newer is required. Cargo compiles the latest published version on your machine.",
    sourceDescription:
      "Build the latest code from the main branch. Requires Git and Rust 1.99 or newer.",
    update:
      "After installation, run hanafubuki-agent update to update a prebuilt binary, or rerun the Cargo install command. Updates preserve configuration and conversations.",
    start: "Quick start",
    guide: "Full installation guide",
  },
  home: {
    title: "hanafubuki-agent — A coding and operations agent for the terminal",
    description:
      "An AI coding and operations agent for your terminal. Explore code, edit files and run commands, or embed it in your Rust app.",
    installation: "Download",
    quickStart: "Quick start",
    scroll: "Scroll to explore",
    pause: "Pause motion",
    play: "Play motion",
    back: "Back to the start",
    sections: "Chapters",
    chapters: {
      overview: "Overview",
      terminal: "Terminal",
      agents: "Sub-agents",
      sessions: "Sessions",
      integrate: "Integrations",
      install: "Install",
    },
    terminal: {
      title: ["From a prompt", "to a patch"],
      body: "Describe a bug in your terminal. The agent finds the code, shows you the diff and runs the tests. You choose which actions need approval.",
      guide: "Terminal guide",
      permissions: "Permissions",
      prompt: "Fix the empty list error and run tests.",
      result: "All tests passed",
    },
    agents: {
      title: ["One task,", "several roles"],
      body: "Send one sub-agent to trace a call and another to check test coverage. Pick a model, instructions and tools for each role. The lead agent brings their findings together.",
      guide: "Configure roles",
      lead: "Lead agent",
      read: "Trace calls",
      review: "Check tests",
    },
    sessions: {
      title: ["Close the terminal.", "Keep working."],
      body: "The default background service keeps accepted tasks running after you disconnect. Come back with one command to see progress and pick up the conversation.",
      guide: "Resume a session",
      remote: "Connect remotely",
      start: "Tests started",
      leave: "Disconnected",
      done: "Tests passed",
      return: "Reconnected",
    },
    integrate: {
      title: ["Your tools,", "your runtime"],
      body: "Connect services with MCP and reuse workflows with Skills. Stream events to CI with exec\u00a0--json or embed the same runtime in your Rust app.",
      tools: "Connect MCP",
      scripts: "Automate",
      embed: "Embed in Rust",
    },
    install: {
      title: "One command to start",
      options: "More downloads",
    },
  },
} as const satisfies SiteCopy;

const SITE_COPY: Record<Locale, SiteCopy> = { "zh-CN": zhCN, en };

export function getSiteCopy(locale: Locale): SiteCopy {
  return SITE_COPY[locale];
}

export function useSiteLocale(): Locale {
  const { locale } = useI18n();
  return isLocale(locale) ? locale : DEFAULT_LOCALE;
}

export function useSiteCopy(): SiteCopy {
  return getSiteCopy(useSiteLocale());
}

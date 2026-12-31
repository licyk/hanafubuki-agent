//! `cargo xtask check-dependencies`: the direction of the workspace's
//! dependencies, read from `cargo metadata`.
//!
//! Hanafubuki depends on this repository, never the reverse, so no workspace
//! package may depend on a `hanafubuki*` package that is not one of its own
//! members, from any source. Inside the workspace, each member may depend
//! only on the members its row of [`LAYERS`] allows, and the plugin
//! architecture's rules ([`rule_violations`]) hold whatever the table says:
//! the kernel depends on no plugin; a plugin depends on the plugin API and on
//! no other plugin, the kernel or the facade; the facade mounts every plugin
//! and alone reads the configuration; model-api cannot reach the context
//! section kinds; the plugin host depends on no member but the foundation;
//! kardia stays inside the host, the plugin API, the kernel, the plugins and
//! the facade; and its loader and guest bridge (kardia-loader, kardia-hmr)
//! inside the guest host.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

/// Each member and the members it may depend on (normal, dev or build), by
/// layer from the bottom (site/content/docs/architecture.en.mdx, "Crates and
/// layers"). The table is
/// enforced once it has rows: every member then needs one.
const LAYERS: &[(&str, &[&str])] = &[
    // Neutral mechanisms.
    ("hanafubuki-agent-foundation", &[]),
    ("hanafubuki-agent-tool-contracts", &[]),
    ("hanafubuki-agent-extension-types", &[]),
    (
        "hanafubuki-agent-app-server-protocol",
        &["hanafubuki-agent-extension-types"],
    ),
    (
        "hanafubuki-agent-app-server-client",
        &[
            FOUNDATION,
            "hanafubuki-agent-app-server-protocol",
            "hanafubuki-agent-local-socket",
        ],
    ),
    // Which caller a listening server serves, from the credential it
    // presents; it reaches nothing of this repository's.
    ("hanafubuki-agent-websocket-auth", &[]),
    // A Unix domain socket on every platform, for a host on this machine.
    ("hanafubuki-agent-local-socket", &[]),
    // The server over the protocol, driving the Agent through the facade.
    (
        "hanafubuki-agent-app-server",
        &[
            CONTRACTS,
            FACADE,
            "hanafubuki-agent-app-server-client",
            "hanafubuki-agent-app-server-protocol",
            "hanafubuki-agent-websocket-auth",
            "hanafubuki-agent-local-socket",
            "hanafubuki-agent-plugin-remote",
        ],
    ),
    ("hanafubuki-agent-process", &[FOUNDATION]),
    ("hanafubuki-agent-runtime", &[FOUNDATION]),
    (HOST, &[FOUNDATION]),
    // Domains.
    ("hanafubuki-agent-approval", &[FOUNDATION]),
    ("hanafubuki-agent-compression", &[]),
    ("hanafubuki-agent-skills", &[FOUNDATION]),
    ("hanafubuki-agent-web-search", &[FOUNDATION]),
    (MODEL_API, &[FOUNDATION, TOOL_CONTRACTS]),
    ("hanafubuki-agent-workspace-fs", &[APPROVAL, FOUNDATION]),
    (WORKTREE, &[FOUNDATION, PROCESS]),
    (
        PACKAGES,
        &[FOUNDATION, PROCESS, "hanafubuki-agent-extension-types"],
    ),
    (HOOKS, &[FOUNDATION, PACKAGES, PROCESS]),
    (SANDBOX, &[FOUNDATION]),
    (
        "hanafubuki-agent-execution",
        &[APPROVAL, FOUNDATION, PROCESS, SANDBOX],
    ),
    (
        "hanafubuki-agent-mcp",
        &[FOUNDATION, HOST, PROCESS, TOOL_CONTRACTS],
    ),
    (
        "hanafubuki-agent-memory",
        &[FOUNDATION, MODEL_API, TOOL_CONTRACTS],
    ),
    // The plugin API.
    (
        CONTRACTS,
        &[
            APPROVAL,
            FOUNDATION,
            HOST,
            TOOL_CONTRACTS,
            "hanafubuki-agent-extension-types",
        ],
    ),
    ("hanafubuki-agent-settings-types", &[FOUNDATION]),
    (
        "hanafubuki-agent-client-types",
        &[
            "hanafubuki-agent-settings-types",
            "hanafubuki-agent-contracts",
            "hanafubuki-agent-execution",
            "hanafubuki-agent-foundation",
            "hanafubuki-agent-hooks",
            "hanafubuki-agent-host",
            "hanafubuki-agent-mcp",
            "hanafubuki-agent-model-api",
            "hanafubuki-agent-packages",
            "hanafubuki-agent-session-types",
        ],
    ),
    (
        "hanafubuki-agent-session-types",
        &[
            APPROVAL,
            "hanafubuki-agent-compression",
            CONTRACTS,
            FOUNDATION,
            MODEL_API,
            SKILLS,
            TOOL_CONTRACTS,
        ],
    ),
    // The kernel, and the history of its sessions.
    (
        KERNEL,
        &[
            "hanafubuki-agent-session-types",
            APPROVAL,
            "hanafubuki-agent-compression",
            CONTRACTS,
            FOUNDATION,
            MODEL_API,
            SKILLS,
            TOOL_CONTRACTS,
        ],
    ),
    ("hanafubuki-agent-history", &[FOUNDATION, KERNEL]),
    // Plugins.
    (
        "hanafubuki-agent-plugin-execution",
        &[
            APPROVAL,
            CONTRACTS,
            "hanafubuki-agent-execution",
            FOUNDATION,
            SANDBOX,
            TOOL_CONTRACTS,
        ],
    ),
    (
        "hanafubuki-agent-plugin-mcp",
        &[
            APPROVAL,
            CONTRACTS,
            FOUNDATION,
            MCP,
            PROCESS,
            TOOL_CONTRACTS,
        ],
    ),
    (
        "hanafubuki-agent-plugin-web",
        &[
            PROCESS,
            APPROVAL,
            CONTRACTS,
            FOUNDATION,
            TOOL_CONTRACTS,
            "hanafubuki-agent-web-search",
        ],
    ),
    (
        "hanafubuki-agent-plugin-workspace-fs",
        &[
            APPROVAL,
            CONTRACTS,
            FOUNDATION,
            TOOL_CONTRACTS,
            SANDBOX,
            "hanafubuki-agent-workspace-fs",
        ],
    ),
    (
        "hanafubuki-agent-plugin-worktree",
        &[CONTRACTS, FOUNDATION, PROCESS, WORKTREE],
    ),
    (
        "hanafubuki-agent-plugin-hooks",
        &[CONTRACTS, FOUNDATION, HOOKS, PROCESS, TOOL_CONTRACTS],
    ),
    (
        "hanafubuki-agent-plugin-composer-prediction",
        &[CONTRACTS, "hanafubuki-agent-session-types"],
    ),
    (
        "hanafubuki-agent-plugin-trajectory",
        &[CONTRACTS, "hanafubuki-agent-session-types"],
    ),
    // A client of a remote agent: the plugin API and the host-side worker
    // it runs its connection on, nothing of this repository's domains.
    (
        "hanafubuki-agent-plugin-remote",
        &[
            APPROVAL,
            TOOL_CONTRACTS,
            CONTRACTS,
            "hanafubuki-agent-app-server-client",
        ],
    ),
    // The guest host: `RestartPolicy`, which the plugin API does not
    // re-export, comes from the host; the methods a guest calls read the
    // workspace through its policy.
    (
        GUEST_HOST,
        &[
            APPROVAL,
            CONTRACTS,
            FOUNDATION,
            HOST,
            PACKAGES,
            PROCESS,
            SANDBOX,
            TOOL_CONTRACTS,
            "hanafubuki-agent-workspace-fs",
        ],
    ),
    // The configuration.
    (
        CONFIG,
        &[
            "hanafubuki-agent-app-server-client",
            "hanafubuki-agent-app-server-protocol",
            "hanafubuki-agent-settings-types",
            FOUNDATION,
            MCP,
            PACKAGES,
        ],
    ),
    // The facade: the composition over everything below.
    (
        FACADE,
        &[
            "hanafubuki-agent-client-types",
            "hanafubuki-agent-app-server-client",
            "hanafubuki-agent-app-server-protocol",
            APPROVAL,
            CONFIG,
            CONTRACTS,
            "hanafubuki-agent-execution",
            FOUNDATION,
            "hanafubuki-agent-history",
            HOOKS,
            HOST,
            KERNEL,
            MCP,
            "hanafubuki-agent-memory",
            PACKAGES,
            "hanafubuki-agent-plugin-execution",
            "hanafubuki-agent-plugin-hooks",
            "hanafubuki-agent-plugin-mcp",
            GUEST_HOST,
            "hanafubuki-agent-plugin-remote",
            "hanafubuki-agent-plugin-composer-prediction",
            "hanafubuki-agent-plugin-trajectory",
            "hanafubuki-agent-plugin-web",
            "hanafubuki-agent-plugin-workspace-fs",
            "hanafubuki-agent-plugin-worktree",
            PROCESS,
            "hanafubuki-agent-runtime",
            SANDBOX,
            SKILLS,
            TOOL_CONTRACTS,
            "hanafubuki-agent-workspace-fs",
            WORKTREE,
        ],
    ),
    (
        "hanafubuki-agent-ui-host",
        &[HOST, "hanafubuki-agent-extension-types"],
    ),
    // The facade is used only by the real-runtime test harness.
    (
        "hanafubuki-agent-tui",
        &[
            "hanafubuki-agent-ui-host",
            FACADE,
            "hanafubuki-agent-app-server-client",
            "hanafubuki-agent-app-server-protocol",
            "hanafubuki-agent-approval",
            "hanafubuki-agent-client-types",
            "hanafubuki-agent-compression",
            "hanafubuki-agent-contracts",
            "hanafubuki-agent-execution",
            "hanafubuki-agent-foundation",
            "hanafubuki-agent-hooks",
            "hanafubuki-agent-host",
            "hanafubuki-agent-mcp",
            "hanafubuki-agent-memory",
            "hanafubuki-agent-model-api",
            "hanafubuki-agent-packages",
            "hanafubuki-agent-runtime",
            "hanafubuki-agent-session-types",
            "hanafubuki-agent-settings-types",
            "hanafubuki-agent-skills",
        ],
    ),
    ("hanafubuki-agent-update", &[FOUNDATION]),
    (
        "hanafubuki-agent-cli",
        &[
            FACADE,
            "hanafubuki-agent-workspace-fs",
            "hanafubuki-agent-app-server",
            "hanafubuki-agent-app-server-client",
            "hanafubuki-agent-app-server-protocol",
            "hanafubuki-agent-websocket-auth",
            "hanafubuki-agent-local-socket",
            "hanafubuki-agent-runtime",
            "hanafubuki-agent-tui",
            "hanafubuki-agent-update",
        ],
    ),
    ("xtask", &[]),
];

const FACADE: &str = "hanafubuki-agent";
const KERNEL: &str = "hanafubuki-agent-kernel";
const CONTRACTS: &str = "hanafubuki-agent-contracts";
const CONFIG: &str = "hanafubuki-agent-config";
const HOST: &str = "hanafubuki-agent-host";
const FOUNDATION: &str = "hanafubuki-agent-foundation";
const MODEL_API: &str = "hanafubuki-agent-model-api";
const TOOL_CONTRACTS: &str = "hanafubuki-agent-tool-contracts";
const APPROVAL: &str = "hanafubuki-agent-approval";
const PROCESS: &str = "hanafubuki-agent-process";
const MCP: &str = "hanafubuki-agent-mcp";
const SKILLS: &str = "hanafubuki-agent-skills";
const WORKTREE: &str = "hanafubuki-agent-worktree";
const HOOKS: &str = "hanafubuki-agent-hooks";
const PACKAGES: &str = "hanafubuki-agent-packages";
const SANDBOX: &str = "hanafubuki-agent-sandbox";
const GUEST_HOST: &str = "hanafubuki-agent-plugin-packages";
const PLUGIN_PREFIX: &str = "hanafubuki-agent-plugin-";
const KARDIA: [&str; 6] = [
    "kardia",
    "kardia-bridge",
    "kardia-core",
    "kardia-hmr",
    "kardia-loader",
    "kardia-macros",
];
/// The kardia crates only the guest host may use.
const GUEST_KARDIA: [&str; 2] = ["kardia-hmr", "kardia-loader"];

/// The part of `cargo metadata --no-deps` the check reads. Without the
/// dependency graph, `packages` holds exactly the workspace members.
#[derive(Debug, Deserialize)]
pub struct Metadata {
    pub packages: Vec<Package>,
}

#[derive(Debug, Deserialize)]
pub struct Package {
    pub name: String,
    pub dependencies: Vec<Dependency>,
}

/// A declared dependency. `name` is the package name, even when the
/// dependency is renamed in the manifest.
#[derive(Debug, Deserialize)]
pub struct Dependency {
    pub name: String,
    pub kind: Option<String>,
}

pub fn run(root: &Path) -> Result<(), String> {
    let metadata = metadata(root)?;
    let mut violations = violations(&metadata, LAYERS);
    violations.extend(rule_violations(&metadata));

    if violations.is_empty() {
        println!("Dependency check passed.");
        return Ok(());
    }
    Err(format!(
        "dependency violations:\n  {}",
        violations.join("\n  ")
    ))
}

/// Every dependency on a foreign `hanafubuki*` package, and, once `layers`
/// has rows, every internal dependency its member's row does not allow.
pub fn violations(metadata: &Metadata, layers: &[(&str, &[&str])]) -> Vec<String> {
    let members: BTreeSet<&str> = metadata
        .packages
        .iter()
        .map(|package| package.name.as_str())
        .collect();
    let mut violations = Vec::new();
    for package in &metadata.packages {
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            if name.starts_with("hanafubuki") && !members.contains(name) {
                violations.push(format!(
                    "{} depends on {name}, a Hanafubuki crate: this repository depends on no Hanafubuki crate",
                    package.name
                ));
            }
        }
    }
    if !layers.is_empty() {
        layer_violations(metadata, &members, layers, &mut violations);
    }
    violations
}

fn layer_violations(
    metadata: &Metadata,
    members: &BTreeSet<&str>,
    layers: &[(&str, &[&str])],
    violations: &mut Vec<String>,
) {
    for (name, _) in layers {
        if !members.contains(name) {
            violations.push(format!(
                "the layer table names {name}, which is not a workspace member"
            ));
        }
    }
    for package in &metadata.packages {
        let Some((_, allowed)) = layers.iter().find(|(name, _)| *name == package.name) else {
            violations.push(format!(
                "{} has no row in the layer table: add it with the members it may depend on",
                package.name
            ));
            continue;
        };
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            if members.contains(name) && !allowed.contains(&name) {
                violations.push(format!(
                    "{} depends on {name}, which its layer does not allow",
                    package.name
                ));
            }
        }
    }
}

/// Every break of the plugin architecture's rules, whatever [`LAYERS`]
/// allows.
pub fn rule_violations(metadata: &Metadata) -> Vec<String> {
    let is_plugin = |name: &str| name.starts_with(PLUGIN_PREFIX);
    let plugins: Vec<&str> = metadata
        .packages
        .iter()
        .map(|package| package.name.as_str())
        .filter(|name| is_plugin(name))
        .collect();
    let mut violations = client_boundary(metadata);
    for package in &metadata.packages {
        let name = package.name.as_str();
        let depends_on = |other: &str| {
            package
                .dependencies
                .iter()
                .any(|dependency| dependency.name == other)
        };
        let members = package
            .dependencies
            .iter()
            .map(|dependency| dependency.name.as_str())
            .filter(|dependency| dependency.starts_with("hanafubuki"));
        if name == KERNEL {
            for plugin in plugins.iter().filter(|plugin| depends_on(plugin)) {
                violations.push(format!(
                    "{name} depends on the plugin {plugin}; plugins register through {CONTRACTS}"
                ));
            }
        }
        if is_plugin(name) {
            if !depends_on(CONTRACTS) {
                violations.push(format!("{name} does not depend on {CONTRACTS}"));
            }
            for forbidden in [KERNEL, FACADE] {
                if depends_on(forbidden) {
                    violations.push(format!(
                        "{name} depends on {forbidden}; a plugin reaches the Agent through {CONTRACTS}"
                    ));
                }
            }
            for plugin in plugins
                .iter()
                .filter(|plugin| **plugin != name && depends_on(plugin))
            {
                violations.push(format!(
                    "{name} depends on the plugin {plugin}; plugins share services through {CONTRACTS}"
                ));
            }
        }
        if name == FACADE {
            for plugin in plugins.iter().filter(|plugin| !depends_on(plugin)) {
                violations.push(format!(
                    "{name} does not depend on the plugin {plugin}; a plugin crate is mounted from the facade's manifest"
                ));
            }
        } else if depends_on(CONFIG) {
            violations.push(format!(
                "{name} depends on {CONFIG}; only the facade reads the configuration"
            ));
        }
        if name == MODEL_API && depends_on(CONTRACTS) {
            violations.push(format!(
                "{name} depends on {CONTRACTS}; context sections and their renderers are the plugins' (check-model-api-context)"
            ));
        }
        if name == HOST {
            for member in members.filter(|member| *member != FOUNDATION) {
                violations.push(format!(
                    "{name} depends on {member}; the plugin host depends only on kardia and {FOUNDATION}"
                ));
            }
        }
        if depends_on("kardia") {
            violations.push(format!(
                "{name} depends on the kardia facade; depend on kardia-core and kardia-macros"
            ));
        }
        let may_use_kardia = matches!(
            name,
            HOST | CONTRACTS | KERNEL | FACADE | "hanafubuki-agent-ui-host"
        ) || is_plugin(name);
        for kardia in KARDIA.iter().filter(|kardia| depends_on(kardia)) {
            if GUEST_KARDIA.contains(kardia) && name != GUEST_HOST {
                violations.push(format!(
                    "{name} depends on {kardia}; only the guest host ({GUEST_HOST}) may"
                ));
            } else if !may_use_kardia {
                violations.push(format!(
                    "{name} depends on {kardia}; only the plugin host, the plugin API, the kernel, the plugins and the facade may"
                ));
            }
        }
    }
    violations
}

/// The production client must be buildable without an Agent installation.
fn client_boundary(metadata: &Metadata) -> Vec<String> {
    let mut pending = vec!["hanafubuki-agent-tui"];
    let mut seen = BTreeSet::new();
    let mut violations = Vec::new();
    while let Some(name) = pending.pop() {
        if !seen.insert(name) {
            continue;
        }
        if matches!(
            name,
            KERNEL | FACADE | CONFIG | "hanafubuki-agent-app-server"
        ) || name.starts_with(PLUGIN_PREFIX)
        {
            violations.push(format!("the production TUI reaches {name}"));
            continue;
        }
        if let Some(pkg) = metadata.packages.iter().find(|p| p.name == name) {
            pending.extend(
                pkg.dependencies
                    .iter()
                    .filter(|d| d.kind.is_none() && d.name.starts_with("hanafubuki-agent"))
                    .map(|d| d.name.as_str()),
            );
        }
    }
    violations
}

fn metadata(root: &Path) -> Result<Metadata, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = Command::new(cargo)
        .current_dir(root)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .output()
        .map_err(|error| format!("cannot run cargo: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "`cargo metadata` failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("`cargo metadata` output: {error}"))
}

#[cfg(test)]
mod tests;

//! Roles (site/content/docs/roles.en.mdx): named, inheritable definitions
//! of how a session's Agent works, which only narrow it. The configuration
//! reads their definitions per source, and the installed plugins' with
//! their content (`packages/roles.rs`); this module ranks the sources,
//! follows `extends`, merges each chain field by field and keeps where each
//! field came from. A session takes its role from the catalog when it is
//! created or switched (`service/roles.rs`).

mod builtin;
mod reader;
mod resolve;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hanafubuki_agent_config::{AgentConfig, RoleDefinition, RoleLayer, RoleOrigin};
use hanafubuki_agent_foundation::agent_settings::ModelReasoningEffort;
use hanafubuki_agent_kernel::{AgentCapabilityScope, AgentToolScope, ToolPattern};
use parking_lot::{Mutex, RwLock};

pub use builtin::{DEFAULT_ROLE, EXPLORER_ROLE, WORKER_ROLE};
pub(crate) use reader::{AgentRoleCatalogReader, AgentSpawnableRole};

/// The most roles a chain holds: the role itself and the roles it
/// extends, one after the other.
pub const MAX_ROLE_CHAIN: usize = 8;

/// Where a role is defined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentRoleSource {
    /// Compiled into the Agent.
    BuiltIn,
    /// A role file of the installed plugin `id` (`<plugin>@<marketplace>`),
    /// while it is on.
    Package { id: String, origin: RoleOrigin },
    /// A role file or an `[agents]` entry of the user, the profile or a
    /// trusted project.
    Configured {
        layer: RoleLayer,
        origin: RoleOrigin,
    },
}

impl fmt::Display for AgentRoleSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BuiltIn => formatter.write_str("built-in"),
            Self::Package { id, origin } => write!(formatter, "plugin `{id}` {origin}"),
            Self::Configured { layer, origin } => write!(formatter, "{layer} {origin}"),
        }
    }
}

/// One role of a chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRoleLink {
    pub name: String,
    pub source: AgentRoleSource,
}

/// A usable role, its chain merged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentResolvedRole {
    pub name: String,
    pub description: String,
    pub source: AgentRoleSource,
    /// The role, then each role it extends, nearest first.
    pub chain: Vec<AgentRoleLink>,
    /// The chain's instructions, merged.
    pub instructions: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<ModelReasoningEffort>,
    pub spawnable: bool,
    /// What the chain narrows; its `role` is this role's name.
    pub scope: AgentCapabilityScope,
    /// For each field set by the chain (by its key, `tools.allow`), the
    /// roles of the chain whose definition decides it, nearest first.
    pub provenance: BTreeMap<&'static str, Vec<String>>,
}

impl AgentResolvedRole {
    /// What a session takes of the role: its scope narrowed by `global`,
    /// the Agent's `disabledTools`. `default` takes the global patterns
    /// alone; with none set, the empty scope, which a session's record
    /// leaves out.
    pub(crate) fn session_role(&self, global: &AgentCapabilityScope) -> AgentSessionRole {
        AgentSessionRole {
            scope: if self.name == DEFAULT_ROLE {
                // No role of its own, so the snapshot shows none; the
                // global patterns still deny.
                AgentCapabilityScope::default().narrow(global)
            } else {
                self.scope.narrow(global)
            },
            instructions: self.instructions.clone(),
            model: self.model.clone(),
            reasoning_effort: self.reasoning_effort.clone(),
        }
    }
}

/// What a session takes of a role: its scope and instructions, kept by the
/// session, and the model and reasoning effort it selects.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AgentSessionRole {
    pub(crate) scope: AgentCapabilityScope,
    pub(crate) instructions: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) reasoning_effort: Option<ModelReasoningEffort>,
}

/// A role no session can have, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentUnusableRole {
    pub name: String,
    pub source: AgentRoleSource,
    pub reason: String,
}

/// What reading or resolving the roles left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRoleIssue {
    /// The role it is about, when it is about one.
    pub role: Option<String>,
    pub message: String,
}

impl fmt::Display for AgentRoleIssue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.role {
            Some(role) => write!(formatter, "role `{role}`: {}", self.message),
            None => formatter.write_str(&self.message),
        }
    }
}

/// Every role, resolved: the usable ones, the unusable ones with why, and
/// the issues.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRoleCatalog {
    roles: BTreeMap<String, AgentResolvedRole>,
    unusable: BTreeMap<String, AgentUnusableRole>,
    issues: Vec<AgentRoleIssue>,
    /// What `disabledTools` denies; every role's scope is narrowed by it.
    global: AgentCapabilityScope,
}

/// The roles of one installed plugin that is on, each named
/// `<plugin>:<role>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentPackageRoles {
    /// `<plugin>@<marketplace>`.
    pub(crate) id: String,
    pub(crate) definitions: Vec<RoleDefinition>,
}

impl AgentRoleCatalog {
    /// The roles a started Agent would resolve now, read without starting
    /// it: those `config` defines and those of the installed plugins under
    /// `plugins_root` that it leaves on (none in `safe_mode`), over the
    /// built-in ones. The plugins are read without opening their store
    /// (nothing written, no lock), so this is safe beside a running Agent;
    /// what reading their roles left out is an issue here too, each naming
    /// its plugin, where a running Agent's catalog leaves it to the plugin.
    /// A configuration that cannot be read leaves the built-in roles, with
    /// an issue. Relative prompt paths use the process working directory.
    pub fn load(config: &AgentConfig, plugins_root: &Path, safe_mode: bool) -> Self {
        Self::load_in(config, plugins_root, safe_mode, Path::new("."))
    }

    /// Like [`Self::load`], with the Agent's startup workspace for relative prompt paths.
    pub fn load_in(
        config: &AgentConfig,
        plugins_root: &Path,
        safe_mode: bool,
        workspace: &Path,
    ) -> Self {
        let (packages, package_issues, global) = match config.settings() {
            Ok(settings) => {
                let (packages, issues) =
                    crate::packages::read_installed_roles(plugins_root, &settings, safe_mode);
                (packages, issues, global_scope(&settings))
            }
            Err(error) => (
                Vec::new(),
                vec![format!(
                    "the installed plugins' roles are not read: {error}"
                )],
                AgentCapabilityScope::default(),
            ),
        };
        let mut catalog = Self::load_with(config, packages, global, workspace);
        catalog
            .issues
            .extend(package_issues.into_iter().map(|message| AgentRoleIssue {
                role: None,
                message,
            }));
        catalog
    }

    /// The roles of `config` and of `packages`, over the built-in ones.
    fn load_with(
        config: &AgentConfig,
        packages: Vec<AgentPackageRoles>,
        global: AgentCapabilityScope,
        workspace: &Path,
    ) -> Self {
        match config.role_sources() {
            Ok(sources) => resolve::resolve(packages, sources, global, workspace),
            Err(error) => {
                let mut catalog = resolve::resolve(packages, Vec::new(), global, workspace);
                catalog.issues.push(AgentRoleIssue {
                    role: None,
                    message: format!("the roles of the configuration are not read: {error}"),
                });
                catalog
            }
        }
    }

    /// The usable role `name`.
    pub fn role(&self, name: &str) -> Option<&AgentResolvedRole> {
        self.roles.get(name)
    }

    /// What a session takes of the usable role `name`, its scope narrowed
    /// by the Agent's `disabledTools`.
    pub(crate) fn session_role(&self, name: &str) -> Option<AgentSessionRole> {
        self.roles
            .get(name)
            .map(|role| role.session_role(&self.global))
    }

    /// The usable roles, by name.
    pub fn roles(&self) -> impl Iterator<Item = &AgentResolvedRole> {
        self.roles.values()
    }

    /// The unusable role `name`.
    pub fn unusable_role(&self, name: &str) -> Option<&AgentUnusableRole> {
        self.unusable.get(name)
    }

    /// The unusable roles, by name.
    pub fn unusable(&self) -> impl Iterator<Item = &AgentUnusableRole> {
        self.unusable.values()
    }

    /// What reading and resolving the roles left out, unusable roles
    /// included, in source order.
    pub fn issues(&self) -> &[AgentRoleIssue] {
        &self.issues
    }
}

/// The scope `disabledTools` makes: each pattern a deny pattern of its
/// own, as a role's `tools.deny` would write it. A pattern that cannot be
/// read is left out, as a persisted scope's is.
pub(crate) fn global_scope(
    settings: &hanafubuki_agent_config::AgentSettings,
) -> AgentCapabilityScope {
    AgentCapabilityScope {
        tools: AgentToolScope {
            allow: Vec::new(),
            deny: settings
                .disabled_tools
                .iter()
                .filter_map(|text| match ToolPattern::parse(text) {
                    Ok(pattern) => Some(pattern),
                    Err(error) => {
                        log::warn!("Agent disabled tool pattern `{text}` is left out: {error}");
                        None
                    }
                })
                .collect(),
        },
        ..AgentCapabilityScope::default()
    }
}

/// The instance's role catalog, rebuilt from the configuration and the
/// installed plugins whenever the settings or the plugins are published.
pub(crate) struct AgentRoles {
    /// Held while one is built, so of two rebuilds the later one's read is
    /// the one kept.
    rebuild: Mutex<()>,
    workspace: PathBuf,
    catalog: RwLock<Arc<AgentRoleCatalog>>,
}

impl AgentRoles {
    pub(crate) fn load(
        config: &AgentConfig,
        packages: Vec<AgentPackageRoles>,
        workspace: PathBuf,
    ) -> Self {
        Self {
            rebuild: Mutex::new(()),
            catalog: RwLock::new(Arc::new(AgentRoleCatalog::load_with(
                config,
                packages,
                global_scope(&config.settings().unwrap_or_default()),
                &workspace,
            ))),
            workspace,
        }
    }

    pub(crate) fn current(&self) -> Arc<AgentRoleCatalog> {
        self.catalog.read().clone()
    }

    /// Reads the roles again, with the plugins' roles `packages` gives
    /// (called under the rebuild gate, so the later rebuild reads the later
    /// packages). Blocking: reads the role files.
    pub(crate) fn rebuild(
        &self,
        config: &AgentConfig,
        packages: impl FnOnce() -> Vec<AgentPackageRoles>,
    ) {
        let _rebuild = self.rebuild.lock();
        let catalog = Arc::new(AgentRoleCatalog::load_with(
            config,
            packages(),
            global_scope(&config.settings().unwrap_or_default()),
            &self.workspace,
        ));
        *self.catalog.write() = catalog;
    }
}

#[cfg(test)]
mod tests;

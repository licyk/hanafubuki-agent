//! What the facade's calls on the installed plugins take and return:
//! what to install, what an install or an uninstall did, the marketplaces
//! the user added, and the change the plugin event sink is told of.

use std::path::PathBuf;

use hanafubuki_agent_packages::PackagePermissions;
use serde::{Deserialize, Serialize};

use super::AgentPackageStatus;
use crate::AgentHook;

/// The marketplace a package installed from a directory is filed under
/// when the caller names none: its id is `<name>@local`.
pub const LOCAL_MARKETPLACE: &str = "local";

/// What to install.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AgentPackageSource {
    /// The entry `plugin` of the added marketplace `marketplace`.
    Marketplace { marketplace: String, plugin: String },
    /// The package in the directory `path`, filed under `marketplace`
    /// ([`LOCAL_MARKETPLACE`] when `None`); its manifest names it.
    Directory {
        path: PathBuf,
        marketplace: Option<String>,
    },
    /// The package in the directory `path`, linked for development: used
    /// where it is, never copied nor pinned, and read again whenever it
    /// changes. Filed and named as [`Self::Directory`].
    Linked {
        path: PathBuf,
        marketplace: Option<String>,
    },
}

/// What an install or an update did, and what the package asks for before
/// all of it works.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPackageInstall {
    /// The package as it is now: on, its content loaded.
    pub package: AgentPackageStatus,
    /// Where it was installed: its directory in the cache, or the linked
    /// directory.
    pub root: PathBuf,
    /// The Skills its `commands/` became.
    pub migrated_commands: Vec<String>,
    /// What its manifest's reading left out.
    pub issues: Vec<String>,
    /// Its hooks, which do not run until they are trusted
    /// (`trust_hooks`).
    pub hooks_to_trust: Vec<AgentHook>,
    /// What its code asks for and the user has not granted yet, which its
    /// guest waits for (`grant_package_permissions`); none for a package
    /// of content, which runs no code of its own.
    pub permissions: Option<PackagePermissions>,
}

/// What an uninstall did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPackageUninstall {
    pub id: String,
    /// The data directory a purge deleted.
    pub purged_data: Option<PathBuf>,
}

/// A change to an installed package, as the plugin event sink is told of
/// it (`AgentPluginEventSink::package_changed`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPackageChange {
    /// `<plugin>@<marketplace>`.
    pub id: String,
    pub kind: AgentPackageChangeKind,
    /// Why it failed, for `failed`.
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPackageChangeKind {
    Installed,
    Removed,
    Enabled,
    Disabled,
    Updated,
    /// A call that would have changed it failed; it is as it was.
    Failed,
}

pub use hanafubuki_agent_client_types::{AgentMarketplace, AgentMarketplacePlugin};

/// What adding a marketplace did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMarketplaceAdded {
    pub name: String,
    pub root: PathBuf,
    /// The same source was added before; nothing changed.
    pub already_added: bool,
}

/// What upgrading one marketplace did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMarketplaceUpgrade {
    pub name: String,
    /// Its checkout was replaced by its remote's revision; otherwise it was
    /// up to date (or failed).
    pub upgraded: bool,
    pub error: Option<String>,
}

//! An installed package as the facade reports it.

use hanafubuki_agent_hooks::{HookEntry, HookSource, HookTrust};
use hanafubuki_agent_packages::InstallRecord;
use hanafubuki_agent_skills::SkillCatalogEntry;

use super::LoadedPackage;

pub use hanafubuki_agent_client_types::{
    AgentPackageContent, AgentPackageGuest, AgentPackageStatus,
};

/// `package` with its install `record`, its Skills among `skills`, its
/// hooks among `hooks` and its `guest`.
pub(super) fn package_status(
    package: &LoadedPackage,
    record: Option<&InstallRecord>,
    skills: &[SkillCatalogEntry],
    hooks: &[HookEntry],
    guest: Option<AgentPackageGuest>,
) -> AgentPackageStatus {
    let id = package.id.key();
    let own_hooks = hooks
        .iter()
        .filter(|hook| matches!(&hook.source, HookSource::Plugin { id: owner, .. } if *owner == id))
        .collect::<Vec<_>>();
    let content = AgentPackageContent {
        actions: Vec::new(),
        skills: skills
            .iter()
            .filter(|skill| skill.id.plugin() == Some(id.as_str()))
            .map(|skill| skill.id.as_str().to_string())
            .collect(),
        mcp_servers: package
            .mcp_servers
            .iter()
            .filter(|server| server.enabled)
            .map(|server| server.id.as_str().to_string())
            .collect(),
        hooks: own_hooks.iter().map(|hook| hook.key.clone()).collect(),
        roles: package.roles.iter().map(|role| role.name.clone()).collect(),
    };
    let hooks_to_trust = own_hooks
        .iter()
        .filter(|hook| hook.trust != HookTrust::Trusted)
        .map(|hook| hook.key.clone())
        .collect();
    AgentPackageStatus {
        version: package.version.clone(),
        format: package.format,
        display_name: package.display_name.clone(),
        description: package.description.clone(),
        source: record.and_then(|record| record.source.clone()),
        enabled: package.enabled,
        active: package.active,
        content,
        hooks_to_trust,
        guest,
        issues: package.issues.clone(),
        id,
    }
}

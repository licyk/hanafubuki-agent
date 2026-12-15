//! Inspect what linking a package will expose, without installing it,
//! creating a data directory, granting permissions or starting a guest.

use std::path::Path;

use hanafubuki_agent_hooks::HookCatalog;
use hanafubuki_agent_mcp::McpServerConfig;
use hanafubuki_agent_packages::{load_manifest, InstalledPackage, PackageCode, PluginId};

use super::{content, validate, AgentPackageValidation};
use crate::AgentHook;

/// The MCP configurations and code are for the host's permission checks.
/// Project only the relevant fields for display, never headers or environment values.
pub struct AgentPackagePreview {
    pub id: String,
    pub validation: AgentPackageValidation,
    pub skills: Vec<String>,
    pub mcp_servers: Vec<McpServerConfig>,
    pub hooks: Vec<AgentHook>,
    pub roles: Vec<String>,
    pub code: Option<PackageCode>,
}

pub fn preview_package(root: &Path, marketplace: &str) -> Result<AgentPackagePreview, String> {
    let manifest = load_manifest(root).map_err(|error| error.to_string())?;
    let id = PluginId::new(&manifest.manifest.name, marketplace).map_err(|e| e.to_string())?;
    let (mut validation, roles) = validate::validate(root, &manifest, marketplace);
    let source = InstalledPackage {
        id,
        version: manifest.manifest.version.clone().unwrap_or_default(),
        root: root.to_path_buf(),
        manifest: None,
        record: None,
        // There is no installed data directory to expand yet.
        data_root: root.to_path_buf(),
        issues: Vec::new(),
    };
    let mut skills = Vec::new();
    for path in content::skill_roots(&source, &manifest, &manifest.manifest.name) {
        let preview = path.preview();
        skills.extend(preview.entries.into_iter().map(|entry| entry.name));
        validation.issues.extend(
            preview
                .issues
                .into_iter()
                .filter(|issue| {
                    issue.severity == hanafubuki_agent_skills::SkillIssueSeverity::Error
                })
                .map(|issue| issue.message),
        );
    }
    let servers = content::mcp_servers(&source, &manifest);
    validation.issues.extend(
        servers
            .errors
            .into_iter()
            .map(|e| format!("MCP server {}: {}", e.name, e.message)),
    );
    let hooks = content::hooks(&source, &manifest, &mut validation.issues)
        .map(|plugin| HookCatalog::preview(&plugin))
        .unwrap_or_default();
    validation.issues.extend(hooks.diagnostics);
    Ok(AgentPackagePreview {
        id: source.id.key(),
        validation,
        skills,
        mcp_servers: servers.servers,
        hooks: hooks.hooks.iter().map(crate::service::agent_hook).collect(),
        roles,
        code: manifest.manifest.code,
    })
}

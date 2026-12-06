//! The person's instructions (`instructions` or `instructionsFile` in
//! `config.toml`), which replace this build's own text for the work they
//! describe. The file wins; an unreadable or empty one falls back to the
//! text and says so, because a configuration mistake must not stop the
//! Agent or silently discard what the person wrote.

use std::path::{Path, PathBuf};

use hanafubuki_agent_foundation::paths::ResolvedPath;

/// What the configuration asked for, before the file is read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentConfiguredInstructions {
    /// `instructions`: the text itself.
    pub text: Option<String>,
    /// `instructionsFile`: a path, relative to the workspace when it is not
    /// absolute.
    pub file: Option<String>,
}

/// The instructions to use, and what reading them reported.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentResolvedInstructions {
    /// `None` when neither key was set, or neither could be used: the build's
    /// own instructions then apply.
    pub text: Option<String>,
    pub warnings: Vec<String>,
}

/// The text `configured` names, read against `workspace`; the file wins, and
/// a file that is missing, unreadable or empty falls back to the inline text
/// with a warning.
pub fn resolve_configured_instructions(
    configured: &AgentConfiguredInstructions,
    workspace: &Path,
) -> AgentResolvedInstructions {
    let mut warnings = Vec::new();
    let inline = configured
        .text
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    let Some(path) = configured
        .file
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
    else {
        return AgentResolvedInstructions {
            text: inline,
            warnings,
        };
    };
    let resolved = resolve_against(path, workspace);
    match std::fs::read_to_string(&resolved) {
        Ok(content) => {
            let content = content.trim();
            if content.is_empty() {
                warnings.push(format!(
                    "the instructions file {} is empty; {} is used instead",
                    resolved.display(),
                    if inline.is_some() {
                        "`instructions`"
                    } else {
                        "the Agent's own instructions"
                    }
                ));
                return AgentResolvedInstructions {
                    text: inline,
                    warnings,
                };
            }
            AgentResolvedInstructions {
                text: Some(content.to_string()),
                warnings,
            }
        }
        Err(error) => {
            warnings.push(format!(
                "the instructions file {} could not be read ({error}); {} is used instead",
                resolved.display(),
                if inline.is_some() {
                    "`instructions`"
                } else {
                    "the Agent's own instructions"
                }
            ));
            AgentResolvedInstructions {
                text: inline,
                warnings,
            }
        }
    }
}

/// `path` as a filesystem path, resolved against `workspace` when relative.
fn resolve_against(path: &str, workspace: &Path) -> PathBuf {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        return candidate.to_path_buf();
    }
    ResolvedPath::resolve(workspace.join(candidate))
        .map(|resolved| resolved.native().to_path_buf())
        .unwrap_or_else(|_| workspace.join(candidate))
}

/// `host`'s instructions with the person's configuration over them: their
/// text replaces what this build says about the work they describe, and a
/// file that cannot be used falls back and is reported. Read once per
/// instance, so the text is fixed for every session it hosts.
pub(crate) fn host_instructions(
    config: &hanafubuki_agent_config::AgentConfig,
    host: &crate::AgentHostInstructions,
    workspace: &std::path::Path,
) -> crate::AgentHostInstructions {
    let requested = match config.standalone_settings() {
        Ok(settings) => AgentConfiguredInstructions {
            text: settings.instructions,
            file: settings.instructions_file,
        },
        Err(error) => {
            log::warn!("agent instructions: the configuration could not be read: {error}");
            AgentConfiguredInstructions::default()
        }
    };
    let configured = resolve_configured_instructions(&requested, workspace);
    for warning in &configured.warnings {
        log::warn!("agent instructions: {warning}");
    }
    crate::AgentHostInstructions {
        configured: configured.text,
        ..host.clone()
    }
}

/// The base instructions for `host`, and whether they are the person's: the
/// flag tells the model layer that no template may replace them.
pub(crate) fn base(host: &crate::AgentHostInstructions) -> (std::sync::Arc<str>, bool) {
    let configured = host
        .configured
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty());
    (crate::agent_base_instructions(host).into(), configured)
}

#[cfg(test)]
mod tests;

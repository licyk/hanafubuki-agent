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
    resolve_prompt(
        configured.text.as_deref(),
        configured.file.as_deref(),
        || Ok(workspace.to_owned()),
        "instructions",
        "the Agent's own instructions",
    )
}

/// Shared precedence for a configurable prompt. Only a relative file
/// needs its session workspace resolved.
fn resolve_prompt(
    inline: Option<&str>,
    file: Option<&str>,
    workspace: impl FnOnce() -> Result<PathBuf, String>,
    key: &str,
    default_label: &str,
) -> AgentResolvedInstructions {
    let inline = inline.map(str::trim).filter(|text| !text.is_empty());
    let Some(file) = file.map(str::trim).filter(|path| !path.is_empty()) else {
        return AgentResolvedInstructions {
            text: inline.map(str::to_owned),
            warnings: Vec::new(),
        };
    };
    match read_prompt_file(Path::new(file), workspace, None) {
        Ok(text) => AgentResolvedInstructions {
            text: Some(text),
            warnings: Vec::new(),
        },
        Err(problem) => {
            let fallback = inline.map_or_else(|| default_label.to_owned(), |_| format!("`{key}`"));
            AgentResolvedInstructions {
                text: inline.map(str::to_owned),
                warnings: vec![format!(
                    "{key} file {file} {problem}; {fallback} is used instead"
                )],
            }
        }
    }
}

pub(crate) fn compaction_prompt(
    settings: &hanafubuki_agent_config::AgentCompactionSettings,
    workspace: impl FnOnce() -> Result<PathBuf, String>,
) -> Option<String> {
    let resolved = resolve_prompt(
        settings.prompt.as_deref(),
        settings.prompt_file.as_deref(),
        workspace,
        "compaction.prompt",
        "the built-in summary prompt",
    );
    for warning in resolved.warnings {
        log::warn!("{warning}");
    }
    resolved.text
}

/// A package may only supply prompts inside its own installation.
pub(crate) enum RolePromptRoot<'a> {
    Workspace(&'a Path),
    Package(&'a Path),
}

impl RolePromptRoot<'_> {
    /// Keep the role's inline text exactly as entered on failure. An absent
    /// local prompt still participates in the usual append/replace rules.
    pub(crate) fn apply(
        self,
        file: Option<String>,
        inline: &mut Option<String>,
    ) -> Result<(), String> {
        let Some(file) = file else {
            return Ok(());
        };
        let (base, package) = match self {
            Self::Workspace(root) => (root, None),
            Self::Package(root) => (root, Some(root)),
        };
        let file = file.trim();
        match read_prompt_file(Path::new(file), || Ok(base.to_owned()), package) {
            Ok(text) => {
                *inline = Some(text);
                Ok(())
            }
            Err(problem) => {
                let fallback = if inline.is_some() {
                    "using `instructions` instead"
                } else {
                    "this role contributes no instructions of its own"
                };
                Err(format!("`instructionsFile` {file} {problem}; {fallback}"))
            }
        }
    }
}

fn read_prompt_file(
    file: &Path,
    workspace: impl FnOnce() -> Result<PathBuf, String>,
    package_root: Option<&Path>,
) -> Result<String, String> {
    let path = if file.is_absolute() {
        file.to_owned()
    } else {
        workspace()
            .map_err(|error| format!("could not be resolved ({error})"))?
            .join(file)
    };
    let resolved =
        ResolvedPath::resolve(path).map_err(|error| format!("could not be read ({error})"))?;
    if let Some(root) = package_root {
        let root =
            ResolvedPath::resolve(root).map_err(|error| format!("could not be read ({error})"))?;
        if !resolved.starts_with(&root) {
            return Err("is outside the plugin package".into());
        }
    }
    let content = std::fs::read_to_string(resolved.system())
        .map_err(|error| format!("could not be read ({error})"))?;
    let text = content.trim();
    if text.is_empty() {
        Err("is empty".into())
    } else {
        Ok(text.to_owned())
    }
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

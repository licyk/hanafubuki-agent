//! Bound persistent grants before changing the first DACL.
use hanafubuki_agent_foundation::paths::ResolvedPath;

pub(super) fn check_root(profile: &ResolvedPath, path: &ResolvedPath) -> Result<(), String> {
    let refused = || {
        format!(
        "refusing a Windows sandbox grant on {}: select a project directory outside private user data",
        path.native_text()
    )
    };
    if path.native().parent().is_none() || profile.starts_with(path) {
        return Err(refused());
    }
    if path.starts_with(profile) {
        for name in [
            ".ssh",
            ".tsh",
            ".brev",
            ".gnupg",
            ".aws",
            ".azure",
            ".kube",
            ".docker",
            ".config",
            ".npm",
            ".pki",
            ".terraform.d",
            ".codex",
            ".claude",
            ".hanafubuki-agent",
        ] {
            let private =
                ResolvedPath::resolve_child(profile, name.as_ref()).map_err(|e| e.to_string())?;
            if path.starts_with(&private) {
                return Err(refused());
            }
        }
        let app_data =
            ResolvedPath::resolve_child(profile, "AppData".as_ref()).map_err(|e| e.to_string())?;
        if path.starts_with(&app_data) {
            let local = ResolvedPath::resolve_child(&app_data, "Local".as_ref())
                .map_err(|e| e.to_string())?;
            let temp =
                ResolvedPath::resolve_child(&local, "Temp".as_ref()).map_err(|e| e.to_string())?;
            if !path.starts_with(&temp) {
                return Err(refused());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

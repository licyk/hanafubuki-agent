//! A disposable profile for one runner. Only the helper changes its environment.
use std::path::PathBuf;

use hanafubuki_agent_foundation::paths::ResolvedPath;
use tempfile::TempDir;

use super::super::{acl, token::LocalSid};
use super::security;

pub(super) struct CommandHome {
    _directory: TempDir,
    root: ResolvedPath,
}

impl CommandHome {
    pub(super) fn create(
        installation: &ResolvedPath,
        account: &LocalSid,
        roots: &mut Vec<PathBuf>,
    ) -> Result<Self, String> {
        let directory = tempfile::tempdir_in(installation.system()).map_err(|e| e.to_string())?;
        let root = ResolvedPath::resolve(directory.path()).map_err(|e| e.to_string())?;
        security::protect_secrets(root.system(), &security::current_user_sid()?)?;
        let writable = replace_temp(roots, &std::env::temp_dir(), &root)?;
        if writable {
            acl::ensure_allow_write_ace(root.system(), account).map_err(|e| e.to_string())?;
        } else {
            acl::ensure_allow_read_ace(root.system(), account).map_err(|e| e.to_string())?;
        }
        for name in ["Local", "Roaming", "Temp", "Cargo"] {
            let path = root.system().join(name);
            std::fs::create_dir(&path).map_err(|e| e.to_string())?;
            if !writable {
                acl::ensure_allow_read_ace(&path, account).map_err(|e| e.to_string())?;
            }
        }
        Ok(Self {
            _directory: directory,
            root,
        })
    }

    pub(super) fn owns(&self, path: &ResolvedPath) -> bool {
        path.key() == self.root.key()
    }

    pub(super) fn install(&self) {
        let home = self.root.native();
        for key in ["USERPROFILE", "HOME"] {
            std::env::set_var(key, home);
        }
        for (key, name) in [
            ("APPDATA", "Roaming"),
            ("LOCALAPPDATA", "Local"),
            ("XDG_CONFIG_HOME", "Roaming"),
            ("XDG_DATA_HOME", "Local"),
            ("XDG_CACHE_HOME", "Local"),
            ("CARGO_HOME", "Cargo"),
            ("TMP", "Temp"),
            ("TEMP", "Temp"),
            ("TMPDIR", "Temp"),
        ] {
            std::env::set_var(key, home.join(name));
        }
        for key in ["HOMEDRIVE", "HOMEPATH", "HOMESHARE"] {
            std::env::remove_var(key);
        }
    }
}

/// Workspace-write includes the caller's TEMP. Give that capability to this
/// command's disposable tree instead, without expanding read-only policies.
fn replace_temp(
    roots: &mut Vec<PathBuf>,
    temp: &std::path::Path,
    home: &ResolvedPath,
) -> Result<bool, String> {
    if roots.is_empty() {
        return Ok(false);
    }
    let temp = ResolvedPath::resolve(temp).map_err(|e| e.to_string())?;
    let before = roots.len();
    roots.retain(|root| !ResolvedPath::resolve(root).is_ok_and(|p| p.key() == temp.key()));
    if before == roots.len() {
        return Ok(false);
    }
    roots.push(home.native().to_path_buf());
    Ok(true)
}

#[cfg(test)]
mod tests;

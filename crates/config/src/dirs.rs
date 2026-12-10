//! Where the standalone Agent keeps its configuration and its data.

use std::path::PathBuf;

/// Names one directory that holds both the configuration and the data, in
/// place of the operating system's directories.
pub const AGENT_HOME_ENV: &str = "HANAFUBUKI_AGENT_HOME";

const APPLICATION_DIRECTORY: &str = "hanafubuki-agent";

/// The standalone Agent's two directories. A host names its own instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentDirs {
    /// `config.toml`, `providers.toml`, `mcp.toml`.
    pub config_dir: PathBuf,
    /// History, memory, Skills, logs and the lock (`AgentStoragePaths`).
    pub data_dir: PathBuf,
}

impl AgentDirs {
    /// Stable daemon identity for this configuration and data directory pair.
    pub fn instance_id(&self) -> Result<String, String> {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        for path in [&self.config_dir, &self.data_dir] {
            let key = directory_key(path)?.digest_bytes();
            digest.update((key.len() as u64).to_be_bytes());
            digest.update(key);
        }
        use std::fmt::Write;
        let mut id = String::new();
        for byte in digest.finalize() {
            write!(id, "{byte:02x}").expect("writing to a String");
        }
        Ok(id)
    }

    /// The directories of this process: [`AGENT_HOME_ENV`] when it is set,
    /// the operating system's otherwise.
    pub fn standalone() -> Result<Self, String> {
        Self::resolve(
            std::env::var_os(AGENT_HOME_ENV)
                .filter(|home| !home.is_empty())
                .map(PathBuf::from),
        )
    }

    /// `home` holds both, as Codex's `CODEX_HOME` does (a relative one is
    /// taken from the working directory). Without it, `hanafubuki-agent` in
    /// the user's configuration and data directories: on Linux
    /// `~/.config/hanafubuki-agent` and `~/.local/share/hanafubuki-agent`, on
    /// macOS and Windows one directory, since their two are the same.
    pub fn resolve(home: Option<PathBuf>) -> Result<Self, String> {
        if let Some(home) = home {
            let home = std::path::absolute(&home).map_err(|error| {
                format!("{AGENT_HOME_ENV} {} is unusable: {error}", home.display())
            })?;
            return Ok(Self {
                config_dir: home.clone(),
                data_dir: home,
            });
        }
        let missing = |kind: &str| {
            format!("the operating system names no {kind} directory; set {AGENT_HOME_ENV}")
        };
        Ok(Self {
            config_dir: dirs::config_dir()
                .ok_or_else(|| missing("configuration"))?
                .join(APPLICATION_DIRECTORY),
            data_dir: dirs::data_dir()
                .ok_or_else(|| missing("data"))?
                .join(APPLICATION_DIRECTORY),
        })
    }
}

fn directory_key(
    path: &std::path::Path,
) -> Result<hanafubuki_agent_foundation::paths::PathKey, String> {
    use hanafubuki_agent_foundation::paths::{normalize_path, ResolvedPath};
    let path = normalize_path(path.to_path_buf())?;
    for ancestor in path.ancestors() {
        match ResolvedPath::resolve(ancestor) {
            Ok(mut resolved) => {
                for name in path
                    .strip_prefix(ancestor)
                    .map_err(|e| e.to_string())?
                    .iter()
                {
                    resolved =
                        ResolvedPath::resolve_child(&resolved, name).map_err(|e| e.to_string())?;
                }
                return Ok(resolved.key().clone());
            }
            Err(error) if error.is_not_found() => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err(format!("cannot resolve {}", path.display()))
}

#[cfg(test)]
mod tests;

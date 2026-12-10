//! Home-relative paths are interpreted on the machine that owns the filesystem.
use std::borrow::Cow;
use std::path::Path;

pub fn expand_home(path: &Path) -> Result<Cow<'_, Path>, String> {
    match path.strip_prefix("~") {
        Ok(rest) => std::env::home_dir()
            .map(|home| Cow::Owned(home.join(rest)))
            .ok_or_else(|| "the server has no home directory".to_string()),
        Err(_) => Ok(Cow::Borrowed(path)),
    }
}

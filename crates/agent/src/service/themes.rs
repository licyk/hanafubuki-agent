use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
impl super::AgentApplicationService {
    /// The standalone and embedded hosts keep custom syntax themes under the data root.
    pub fn interface_themes(&self) -> Result<BTreeMap<String, Vec<u8>>, String> {
        let dir = self.interface_storage.root.join("themes");
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Default::default()),
            Err(error) => {
                return Err(format!(
                    "could not list themes at {}: {error}",
                    dir.display()
                ))
            }
        };
        let mut themes = BTreeMap::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("tmTheme")
                || !entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                continue;
            }
            if let Some(name) = path.file_stem().and_then(|n| n.to_str()) {
                themes.insert(name.to_string(), fs::read(&path).unwrap_or_default());
            }
        }
        Ok(themes)
    }
}

//! Modified from OpenAI Codex af71942309 (Apache-2.0).

use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

pub mod model;
use model::*;
mod ad_hoc_note;
mod list;
mod path;
mod read;
mod search;

#[derive(Debug, Clone)]
pub struct LocalMemoriesBackend {
    root: PathBuf,
    notes: Option<PathBuf>,
}

impl LocalMemoriesBackend {
    pub fn from_memory_root(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            notes: None,
        }
    }

    /// The publisher replaces the artifacts as a unit. Pending notes live outside
    /// that directory but are visible under extensions/ in the same tool namespace.
    pub fn published(artifacts: PathBuf, notes: PathBuf) -> Self {
        Self {
            root: artifacts,
            notes: Some(notes),
        }
    }

    fn view(&self, relative: Option<&str>) -> &Path {
        if relative.is_some_and(|path| Path::new(path).starts_with("extensions")) {
            if let Some(notes) = &self.notes {
                return notes;
            }
        }
        &self.root
    }

    fn hidden(&self, path: &Path) -> bool {
        path::is_hidden_path(path)
            || (self.notes.is_some() && path == self.root.join("manifest.json"))
    }

    pub(crate) fn resolve_scoped_path(
        &self,
        relative_path: Option<&str>,
    ) -> Result<PathBuf, MemoriesBackendError> {
        let root = self.view(relative_path);
        if let Some(metadata) = Self::metadata_or_none(root)? {
            path::reject_symlink("memory root", &metadata)?;
        }
        let Some(relative_path) = relative_path else {
            return Ok(root.to_owned());
        };
        let relative = Path::new(relative_path);
        if relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        }) {
            return Err(MemoriesBackendError::invalid_path(
                relative_path,
                "must stay within the memories root",
            ));
        }
        if relative.components().any(path::is_hidden_component) || self.hidden(&root.join(relative))
        {
            return Err(MemoriesBackendError::NotFound {
                path: relative_path.to_string(),
            });
        }

        let components = relative.components().collect::<Vec<_>>();
        let mut scoped_path = root.to_owned();
        for (idx, component) in components.iter().enumerate() {
            scoped_path.push(component.as_os_str());

            let Some(metadata) = Self::metadata_or_none(&scoped_path)? else {
                for remaining_component in components.iter().skip(idx + 1) {
                    scoped_path.push(remaining_component.as_os_str());
                }
                return Ok(scoped_path);
            };

            path::reject_symlink(&path::display_relative_path(root, &scoped_path), &metadata)?;
            if idx + 1 < components.len() && !metadata.is_dir() {
                return Err(MemoriesBackendError::invalid_path(
                    relative_path,
                    "traverses through a non-directory path component",
                ));
            }
        }

        Ok(scoped_path)
    }

    fn metadata_or_none(path: &Path) -> Result<Option<std::fs::Metadata>, MemoriesBackendError> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) => Ok(Some(metadata)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }
}

impl LocalMemoriesBackend {
    pub fn add_ad_hoc_note(
        &self,
        request: AddAdHocMemoryNoteRequest,
    ) -> Result<AddAdHocMemoryNoteResponse, MemoriesBackendError> {
        ad_hoc_note::add_ad_hoc_note(self, request)
    }

    pub fn list(
        &self,
        request: ListMemoriesRequest,
    ) -> Result<ListMemoriesResponse, MemoriesBackendError> {
        list::list(self, request)
    }

    pub fn read(
        &self,
        request: ReadMemoryRequest,
    ) -> Result<ReadMemoryResponse, MemoriesBackendError> {
        read::read(self, request)
    }

    pub fn search(
        &self,
        request: SearchMemoriesRequest,
    ) -> Result<SearchMemoriesResponse, MemoriesBackendError> {
        search::search(self, request)
    }
}

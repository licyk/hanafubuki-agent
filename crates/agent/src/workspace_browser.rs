//! Read-only browsing for a person: any existing path, whatever the
//! conversation's workspace is. A model's file tools keep the workspace
//! boundary of `workspace-fs`; this layer is the interface's documents and
//! directory lists, and its only refusal is the application's protected
//! roots. Relative requests resolve against the first workspace root.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use hanafubuki_agent_foundation::paths::{expand_home, ResolvedPath};

use crate::{AgentApplicationService, AgentSessionId};

/// A workspace directory entry available to a human reader.
pub struct AgentWorkspaceEntry {
    pub path: PathBuf,
    pub directory: bool,
}

pub struct AgentDirectoryListing {
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    pub entries: Vec<AgentWorkspaceEntry>,
}

/// Bytes of a file opened by a human in its conversation's workspace.
pub struct AgentWorkspaceDocument {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

impl AgentApplicationService {
    /// The base relative browse requests resolve against, and the resolved
    /// protected roots a request must stay out of.
    fn browser_base(
        &self,
        session: Option<AgentSessionId>,
    ) -> Result<(ResolvedPath, Vec<ResolvedPath>), String> {
        let roots = match session {
            Some(session) => self.session_workspace_roots(session)?,
            None => self.workspace_roots()?,
        };
        let base = ResolvedPath::resolve(roots.primary()).map_err(|error| error.to_string())?;
        let protected = self
            .workspace
            .protected_roots()
            .iter()
            .filter_map(|root| ResolvedPath::resolve(root).ok())
            .collect();
        Ok((base, protected))
    }

    /// Resolves a request the person's browser made: relative against the
    /// first root, absolute taken as it is, `~` expanded, symlinks
    /// followed, and the application's protected roots refused. The path
    /// must exist, as any listing or preview of it does.
    fn resolve_browser_entry(
        base: &ResolvedPath,
        protected: &[ResolvedPath],
        value: &Path,
    ) -> Result<ResolvedPath, String> {
        let value = expand_home(value)?;
        let joined = base
            .join_request(&value)
            .map_err(|error| error.to_string())?;
        let resolved = ResolvedPath::resolve(joined).map_err(|error| error.to_string())?;
        if protected.iter().any(|root| resolved.starts_with(root)) {
            return Err(format!(
                "{} is an application-owned path",
                resolved.native_text()
            ));
        }
        Ok(resolved)
    }

    /// A single directory, with its accessible children. A disappearing child
    /// or a symlink leading outside the workspace does not hide its siblings.
    pub fn browse_workspace_directory(
        &self,
        session: Option<AgentSessionId>,
        path: &Path,
    ) -> Result<AgentDirectoryListing, String> {
        let (base, protected) = self.browser_base(session)?;
        let directory = Self::resolve_browser_entry(&base, &protected, path)?;
        let children = fs::read_dir(directory.system()).map_err(|e| e.to_string())?;
        let mut entries = Vec::new();
        for entry in children.flatten() {
            let child = directory.native().join(entry.file_name());
            let Ok(path) = Self::resolve_browser_entry(&base, &protected, &child) else {
                continue;
            };
            let Ok(meta) = fs::metadata(path.system()) else {
                continue;
            };
            if meta.is_dir() || meta.is_file() {
                entries.push(AgentWorkspaceEntry {
                    path: child,
                    directory: meta.is_dir(),
                });
            }
        }
        entries.sort_by(|a, b| {
            b.directory
                .cmp(&a.directory)
                .then_with(|| a.path.file_name().cmp(&b.path.file_name()))
        });
        let parent = directory
            .native()
            .parent()
            .and_then(|p| Self::resolve_browser_entry(&base, &protected, p).ok())
            .map(|p| p.native().to_owned());
        Ok(AgentDirectoryListing {
            path: directory.native().to_owned(),
            parent,
            entries,
        })
    }

    pub fn resolve_working_directory(
        &self,
        base: Option<&Path>,
        path: &Path,
    ) -> Result<ResolvedPath, String> {
        let roots = self.workspace_roots()?;
        let directory =
            ResolvedPath::resolve(base.unwrap_or(roots.primary())).map_err(|e| e.to_string())?;
        let path = hanafubuki_agent_foundation::paths::expand_home(path)?;
        let path = directory.join_request(&path).map_err(|e| e.to_string())?;
        let resolved = ResolvedPath::resolve(path).map_err(|error| error.to_string())?;
        if !resolved.system().is_dir() {
            return Err(format!("{} is not a directory", resolved.native_text()));
        }
        Ok(resolved)
    }

    /// The subdirectories of `path`, files left out, with no limit of the
    /// workspace around it.
    ///
    /// For choosing where a session works (`/cd`'s picker) — a different
    /// question from the one [`Self::browse_workspace_directory`] answers,
    /// and kept apart from it on purpose: the sidebar and a conversation's
    /// documents must show only what is inside the workspace, while a
    /// directory chosen here is exactly what the workspace is about to
    /// become. `/cd /any/where` already works for any directory that
    /// exists, so being unable to see the path was the only gap.
    ///
    /// Application-owned paths stay refused. One child that cannot be read
    /// does not hide its siblings.
    pub fn list_directories(&self, path: &Path) -> Result<AgentDirectoryListing, String> {
        let resolved = self.resolve_working_directory(None, path)?;
        // The protected roots are compared through the same resolution the
        // policy uses, so `..` in the request cannot walk into one.
        let protected = self
            .workspace
            .protected_roots()
            .iter()
            .filter_map(|root| ResolvedPath::resolve(root).ok())
            .any(|root| resolved.starts_with(&root));
        if protected {
            return Err(format!(
                "{} is an application-owned directory",
                resolved.native_text()
            ));
        }
        let children = fs::read_dir(resolved.system())
            .map_err(|error| format!("{} was not read: {error}", resolved.native_text()))?;
        let mut entries = Vec::new();
        for entry in children.flatten() {
            let child = resolved.native().join(entry.file_name());
            let Ok(meta) = fs::metadata(&child) else {
                continue;
            };
            if meta.is_dir() {
                entries.push(AgentWorkspaceEntry {
                    path: child,
                    directory: true,
                });
            }
        }
        entries.sort_by(|a, b| a.path.file_name().cmp(&b.path.file_name()));
        Ok(AgentDirectoryListing {
            path: resolved.native().to_owned(),
            parent: resolved.native().parent().map(Path::to_owned),
            entries,
        })
    }

    pub fn resolve_document_link(
        &self,
        session: Option<AgentSessionId>,
        document: &Path,
        link: &Path,
    ) -> Result<PathBuf, String> {
        let (base, protected) = self.browser_base(session)?;
        let source = Self::resolve_browser_entry(&base, &protected, document)?;
        let parent = source
            .native()
            .parent()
            .ok_or("document has no parent directory")?;
        Self::resolve_browser_entry(&base, &protected, &parent.join(link))
            .map(|p| p.native().to_owned())
            .map_err(|e| e.to_string())
    }

    /// Reads the bytes for one preview; the bound applies to bytes retained
    /// by the reader, including when the file grows during the read.
    pub fn read_workspace_document(
        &self,
        session: Option<AgentSessionId>,
        path: &Path,
        max_bytes: usize,
    ) -> Result<AgentWorkspaceDocument, String> {
        let (base, protected) = self.browser_base(session)?;
        let path: ResolvedPath = Self::resolve_browser_entry(&base, &protected, path)?;
        let meta = fs::metadata(path.system()).map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("Choose a regular file to preview".into());
        }
        let limit = max_bytes as u64;
        let too_large = || format!("Preview exceeds {max_bytes} bytes");
        if meta.len() > limit {
            return Err(too_large());
        }
        let mut file = fs::File::open(path.system())
            .map_err(|e| e.to_string())?
            .take(limit.saturating_add(1));
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() > max_bytes {
            return Err(too_large());
        }
        Ok(AgentWorkspaceDocument {
            path: path.native().to_owned(),
            bytes,
        })
    }
}

#[cfg(target_os = "macos")]
type DocumentWatcher = notify::PollWatcher;
#[cfg(not(target_os = "macos"))]
type DocumentWatcher = notify::RecommendedWatcher;

/// Keeps the document subscription alive across atomic file replacement.
pub struct AgentWorkspaceWatch {
    _watcher: DocumentWatcher,
}

impl AgentApplicationService {
    pub fn watch_workspace_document(
        &self,
        session: Option<AgentSessionId>,
        path: &Path,
        changed: impl Fn() + Send + 'static,
    ) -> Result<AgentWorkspaceWatch, String> {
        use hanafubuki_agent_foundation::paths::PathKey;
        use notify::{Event, EventKind, RecursiveMode, Watcher};

        let (base, protected) = self.browser_base(session)?;
        let document = Self::resolve_browser_entry(&base, &protected, path)?;
        let parent = document
            .system()
            .parent()
            .ok_or("preview file has no parent directory")?;
        let parent_key = PathKey::of(parent);
        let key = document.key().clone();
        let on_event = move |event: notify::Result<Event>| {
            if let Ok(event) = event {
                // A rescan or a directory-only event can cover an atomic replacement.
                if event.need_rescan()
                    || (!matches!(event.kind, EventKind::Access(_))
                        && event.paths.iter().any(|p| {
                            let path = PathKey::of(p);
                            path == key || path == parent_key
                        }))
                {
                    changed();
                }
            }
        };
        // FSEvents can coalesce a write across detach and reattach. Sample only
        // the open document's metadata so that a fresh watch starts at its current state.
        #[cfg(target_os = "macos")]
        let (target, config) = (
            document.system(),
            notify::Config::default()
                .with_poll_interval(std::time::Duration::from_millis(250))
                .with_follow_symlinks(false),
        );
        #[cfg(not(target_os = "macos"))]
        let (target, config) = (parent, notify::Config::default());
        let mut watcher = DocumentWatcher::new(on_event, config).map_err(|e| e.to_string())?;
        watcher
            .watch(target, RecursiveMode::NonRecursive)
            .map_err(|e| e.to_string())?;
        Ok(AgentWorkspaceWatch { _watcher: watcher })
    }
}

// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

//! Read-only sidebar files for one conversation, with independent document tabs.

mod controls;
pub(crate) use controls::{reader_footer, ReaderAction, ReaderPage};
mod document;
mod image;
pub(crate) use image::{ImagePlacement, Preview as ImagePreview};
mod links;

use std::path::{Path, PathBuf};

use hanafubuki_agent_foundation::paths::PathKey;
use hanafubuki_agent_session_types::AgentSessionId;
use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyEvent, MouseEvent},
    layout::Rect,
};

use crate::agent_bridge::AgentBridge;
use document::Document;
pub(crate) use document::DocumentContent;
use hanafubuki_agent_foundation::file_links::FileLocation as Location;

#[derive(Clone, Debug)]
pub(crate) enum FileTarget {
    Directory(PathBuf),
    Document {
        path: PathBuf,
        line: Option<Location>,
    },
    Roots,
}

impl PartialEq for FileTarget {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Directory(a), Self::Directory(b)) => PathKey::of(a) == PathKey::of(b),
            (Self::Document { path: a, line: x }, Self::Document { path: b, line: y }) => {
                PathKey::of(a) == PathKey::of(b) && x == y
            }
            (Self::Roots, Self::Roots) => true,
            _ => false,
        }
    }
}
impl Eq for FileTarget {}

impl FileTarget {
    pub(crate) fn document(path: PathBuf) -> Self {
        Self::Document { path, line: None }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileEntry {
    pub(crate) label: String,
    pub(crate) target: FileTarget,
}

fn markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["md", "markdown", "mdx"]
                .iter()
                .any(|supported| ext.eq_ignore_ascii_case(supported))
        })
}

impl FileEntry {
    pub(crate) fn is_markdown(&self) -> bool {
        matches!(&self.target, FileTarget::Document { path, .. } if markdown_path(path))
    }

    fn document_key(&self) -> Option<PathKey> {
        match &self.target {
            FileTarget::Document { path, .. } => Some(PathKey::of(path)),
            _ => None,
        }
    }
}

pub(crate) enum FileUpdate {
    Inventory {
        request: u64,
        roots: Vec<PathBuf>,
        error: Option<String>,
    },
    References {
        request: u64,
        insert_at: usize,
        entries: Result<Vec<FileEntry>, String>,
    },
    Directory {
        request: u64,
        entries: Result<Vec<FileEntry>, String>,
    },
    Document {
        request: u64,
        result: Result<(PathBuf, DocumentContent), String>,
    },
}

pub(crate) enum ListingNotice {
    Loading(&'static str),
    Failed(String),
}

#[derive(Default)]
pub(crate) struct SidebarFiles {
    session: Option<AgentSessionId>,
    roots: Vec<PathBuf>,
    inventory: Vec<FileEntry>,
    folder: Option<(PathBuf, Vec<FileEntry>)>,
    inventory_notice: Option<ListingNotice>,
    directory_notice: Option<ListingNotice>,
    documents: Vec<Document>,
    inventory_request: u64,
    history: Option<tokio::sync::watch::Sender<()>>,
    directory_request: u64,
}

impl SidebarFiles {
    pub(crate) fn refresh(&mut self, bridge: &AgentBridge) {
        if self.session.is_some()
            && self.session == bridge.session_id()
            && self
                .history
                .as_ref()
                .is_some_and(|watch| !watch.is_closed())
        {
            self.note_commit();
            if let Some((path, _)) = &self.folder {
                self.directory_request = next_request();
                self.directory_notice = Some(ListingNotice::Loading("Refreshing directory…"));
                bridge.sidebar_directory(path.clone(), self.directory_request);
            }
            return;
        }
        if self.session != bridge.session_id() {
            self.documents.clear();
            self.inventory.clear();
            self.folder = None;
            self.roots.clear();
            self.session = bridge.session_id();
        }
        self.inventory_request = next_request();
        self.inventory_notice = Some(ListingNotice::Loading(if self.inventory.is_empty() {
            "Loading files…"
        } else {
            "Refreshing files…"
        }));
        self.history = Some(bridge.sidebar_inventory(self.inventory_request));
    }

    pub(crate) fn note_commit(&self) {
        if let Some(history) = &self.history {
            history.send_replace(());
        }
    }

    pub(crate) fn relative_path(&self, path: &Path) -> PathBuf {
        self.roots
            .iter()
            .find_map(|root| hanafubuki_agent_foundation::paths::relative_below(path, root))
            .unwrap_or_else(|| path.to_owned())
    }

    pub(crate) fn entries(&self) -> &[FileEntry] {
        self.folder
            .as_ref()
            .map_or(&self.inventory, |(_, entries)| entries)
    }

    pub(crate) fn notice(&self) -> Option<&ListingNotice> {
        if self.folder.is_some() {
            self.directory_notice.as_ref()
        } else {
            self.inventory_notice.as_ref()
        }
    }

    pub(crate) fn apply(&mut self, update: FileUpdate) {
        match update {
            FileUpdate::Inventory {
                request,
                roots,
                error,
            } if request == self.inventory_request => {
                self.roots = roots;
                self.inventory_notice = error.map(ListingNotice::Failed);
                let root_entries = self.roots.iter().map(|root| FileEntry {
                    label: format!("Browse {}/", root.display()),
                    target: FileTarget::Directory(root.clone()),
                });
                self.inventory = root_entries.collect();
            }
            FileUpdate::References {
                request,
                insert_at,
                entries,
            } if request == self.inventory_request => match entries {
                Ok(entries) => {
                    let insert_at = self.roots.len() + insert_at;
                    if insert_at == self.inventory.len() {
                        self.inventory.extend(entries)
                    } else {
                        let new = entries
                            .iter()
                            .filter_map(FileEntry::document_key)
                            .collect::<std::collections::HashSet<_>>();
                        let mut older = self.inventory.split_off(insert_at);
                        older.retain(|entry| {
                            entry.document_key().is_none_or(|key| !new.contains(&key))
                        });
                        self.inventory.extend(entries);
                        self.inventory.extend(older);
                    }
                }
                Err(error) => self.inventory_notice = Some(ListingNotice::Failed(error)),
            },
            FileUpdate::Directory { request, entries } if request == self.directory_request => {
                if let Some((_, list)) = &mut self.folder {
                    match entries {
                        Ok(entries) => {
                            *list = entries;
                            self.directory_notice = None;
                        }
                        Err(error) => self.directory_notice = Some(ListingNotice::Failed(error)),
                    }
                }
            }
            FileUpdate::Document { request, result } => {
                if let Some(doc) = self.documents.iter_mut().find(|doc| doc.request == request) {
                    doc.loaded(result)
                }
            }
            _ => {}
        }
    }

    pub(crate) fn open_paths(&self) -> Vec<PathBuf> {
        self.documents.iter().map(|doc| doc.path.clone()).collect()
    }

    pub(crate) fn open(&mut self, target: FileTarget, bridge: &AgentBridge) -> Option<PathBuf> {
        if self.history.is_none() || self.session != bridge.session_id() {
            self.refresh(bridge);
        }
        match target {
            FileTarget::Roots => {
                self.folder = None;
                self.directory_notice = None;
                None
            }
            FileTarget::Directory(path) => {
                self.directory_request = next_request();
                self.folder = Some((path.clone(), Vec::new()));
                self.directory_notice = Some(ListingNotice::Loading("Loading directory…"));
                bridge.sidebar_directory(path, self.directory_request);
                None
            }
            FileTarget::Document { path, line } => {
                if let Some(doc) = self.doc_mut(&path) {
                    doc.go_to(line);
                    return Some(doc.path.clone());
                }
                let request = next_request();
                let watch = bridge.sidebar_document(path.clone(), request);
                self.documents.push(Document::new(
                    path.clone(),
                    line,
                    request,
                    watch,
                    bridge.workspace_sender(),
                ));
                Some(path)
            }
        }
    }

    fn doc_mut(&mut self, path: &Path) -> Option<&mut Document> {
        let key = PathKey::of(path);
        self.documents
            .iter_mut()
            .find(|doc| PathKey::of(&doc.path) == key || doc.canonical_key() == key)
    }
    pub(crate) fn close(&mut self, path: &Path) {
        self.documents
            .retain(|doc| PathKey::of(&doc.path) != PathKey::of(path));
    }
    pub(crate) fn paint(
        &mut self,
        path: &Path,
        area: Rect,
        buf: &mut Buffer,
        focused: bool,
        animations: bool,
        hover_targets: &mut Vec<Rect>,
    ) -> Option<ImagePlacement> {
        let doc = self.doc_mut(path)?;
        let image = doc.paint(area, buf, focused, animations, hover_targets);
        hover_targets.extend(doc.controls.iter().map(|(r, _)| *r));
        image
    }
    pub(crate) fn control_at(
        &self,
        path: &Path,
        pos: ratatui::layout::Position,
    ) -> Option<ReaderAction> {
        let document = self
            .documents
            .iter()
            .find(|doc| PathKey::of(&doc.path) == PathKey::of(path))?;
        crate::interaction::target_at(&document.controls, pos).cloned()
    }
    pub(crate) fn select_text(&mut self, path: &Path) {
        if let Some(doc) = self.doc_mut(path) {
            doc.select();
        }
    }
    pub(crate) fn captures_pointer(&mut self, path: &Path) -> bool {
        self.doc_mut(path)
            .is_some_and(|doc| doc.reader.captures_pointer())
    }
    pub(crate) fn cancel_pointer(&mut self, path: &Path) {
        if let Some(doc) = self.doc_mut(path) {
            doc.reader.cancel_pointer();
        }
    }
    pub(crate) fn key(
        &mut self,
        path: &Path,
        key: KeyEvent,
        bridge: &AgentBridge,
    ) -> Option<PathBuf> {
        let doc = self.doc_mut(path)?;
        let target = doc.key(key)?;
        bridge.follow_document_link(doc.canonical.clone(), target);
        None
    }
    pub(crate) fn mouse(
        &mut self,
        path: &Path,
        mouse: MouseEvent,
        settings: crate::text_selection::MouseSettings,
        clipboard: &mut crate::clipboard::Clipboard,
    ) -> Option<(PathBuf, FileTarget)> {
        let doc = self.doc_mut(path)?;
        let target = doc.mouse(mouse, settings, clipboard)?;
        Some((doc.canonical.clone(), target))
    }
    pub(crate) fn cursor(&self, path: &Path) -> Option<ratatui::layout::Position> {
        self.documents
            .iter()
            .find(|doc| PathKey::of(&doc.path) == PathKey::of(path))?
            .cursor
    }
    pub(crate) fn captures_key(&self, path: &Path, key: KeyEvent) -> bool {
        self.documents
            .iter()
            .any(|doc| PathKey::of(&doc.path) == PathKey::of(path) && doc.captures_key(key))
    }
    pub(crate) fn paste(&mut self, path: &Path, text: &str) {
        if let Some(doc) = self.doc_mut(path) {
            doc.paste(text)
        }
    }
}

fn next_request() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests;

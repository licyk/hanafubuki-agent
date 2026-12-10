//! Filesystem and paginated transcript reads happen off the UI thread.
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_foundation::paths::PathKey;
use hanafubuki_agent_session_types::{
    AgentHistorySortDirection, AgentSessionId, AgentTranscriptPageRequest,
};
use tokio::sync::watch;

use super::AgentBridge;
use crate::app::WorkspaceEvent;
use crate::app_event::{AppEvent, AppEventSender};
use crate::sidebar_files::{DocumentContent, FileEntry, FileTarget, FileUpdate};

fn send(tx: &AppEventSender, update: FileUpdate) {
    tx.send(AppEvent::Workspace(WorkspaceEvent::Files(Box::new(update))));
}

impl AgentBridge {
    pub(crate) fn workspace_sender(&self) -> AppEventSender {
        self.app_event_tx.untagged()
    }
    pub(crate) fn sidebar_inventory(&self, request: u64) -> watch::Sender<()> {
        let session = self.session_id();
        let tx = self.app_event_tx.untagged();
        let (changed, mut changes) = watch::channel(());
        let backend = self.backend.clone();
        self.io.handle().spawn(async move {
            // The roots are the driven Agent's: a peer's files are listed
            // from the peer, which is where its session's work is.
            let roots = backend.workspace_roots(session).await;
            let (roots, error) = match roots {
                Ok(roots) => (roots, None),
                Err(error) => (vec![], Some(error)),
            };
            send(
                &tx,
                FileUpdate::Inventory {
                    request,
                    roots,
                    error,
                },
            );
            let Some(id) = session else {
                return;
            };
            let mut newest = None;
            loop {
                let mut seen = HashSet::<PathKey>::new();
                let mut insert_at = 0;
                let mut cursor = None;
                let mut through_revision = None;
                let mut head = None;
                loop {
                    if changes.has_changed().is_err() {
                        return;
                    }
                    let query = AgentTranscriptPageRequest {
                        session_id: id,
                        page_size: super::commands::REPLAYED_ITEMS,
                        cursor,
                        direction: AgentHistorySortDirection::Descending,
                        through_revision,
                    };
                    let page = match backend.file_references(query).await {
                        Ok(page) => page,
                        Err(error) => {
                            send(
                                &tx,
                                FileUpdate::References {
                                    request,
                                    insert_at,
                                    entries: Err(error),
                                },
                            );
                            break;
                        }
                    };
                    let mut reached_head = false;
                    let mut entries = Vec::new();
                    for item in page.items {
                        let key = (item.source_session_id, item.item_id, item.item_revision);
                        head.get_or_insert(key);
                        if Some(key) == newest {
                            reached_head = true;
                            break;
                        }
                        for file in item.files {
                            if seen.insert(PathKey::of(&file.path)) {
                                entries.push(FileEntry {
                                    label: file.label,
                                    target: FileTarget::Document {
                                        path: file.path,
                                        line: file.location,
                                    },
                                });
                            }
                        }
                    }
                    if !entries.is_empty() {
                        let count = entries.len();
                        send(
                            &tx,
                            FileUpdate::References {
                                request,
                                insert_at,
                                entries: Ok(entries),
                            },
                        );
                        insert_at += count;
                    }
                    cursor = page.older_cursor;
                    if reached_head || cursor.is_none() {
                        newest = head;
                        break;
                    }
                    through_revision = Some(page.through_revision);
                }
                if changes.changed().await.is_err() {
                    return;
                }
            }
        });
        changed
    }

    pub(crate) fn sidebar_directory(&self, path: PathBuf, request: u64) {
        let tx = self.app_event_tx.untagged();
        let backend = self.backend.clone();
        let session = self.session_id();
        self.io.handle().spawn(async move {
            // The directory is the driven Agent's, so a peer's is listed from
            // the peer.
            let entries = backend.list_directory(session, path).await.map(|list| {
                let back = list
                    .parent
                    .map(|p| FileTarget::Directory(p.into()))
                    .unwrap_or(FileTarget::Roots);
                let mut entries = vec![FileEntry {
                    label: "../".into(),
                    target: back,
                }];
                entries.extend(list.entries.into_iter().map(|e| {
                    if e.directory {
                        FileEntry {
                            label: format!("{}/", e.name),
                            target: FileTarget::Directory(e.path.into()),
                        }
                    } else {
                        FileEntry {
                            label: e.name,
                            target: FileTarget::document(e.path.into()),
                        }
                    }
                }));
                entries
            });
            send(&tx, FileUpdate::Directory { request, entries });
        });
    }

    pub(crate) fn follow_document_link(&self, document: PathBuf, target: FileTarget) {
        let FileTarget::Document { path, line } = target else {
            return;
        };
        let backend = self.backend.clone();
        let tx = self.workspace_sender();
        let session = self.session_id();
        self.io.handle().spawn(async move {
            let target = backend
                .document_link(session, document, path)
                .await
                .map(|path| FileTarget::Document { path, line });
            tx.send(AppEvent::Workspace(WorkspaceEvent::DocumentLink {
                session,
                target,
            }));
        });
    }

    pub(crate) fn sidebar_document(&self, path: PathBuf, request: u64) -> tokio::task::AbortHandle {
        let tx = self.app_event_tx.untagged();
        let session = self.session_id();
        let backend = self.backend.clone();
        self.io
            .handle()
            .spawn(async move {
                let watch_id = format!("sidebar-{request}");
                let mut changes = None;
                let mut previous = None;
                loop {
                    if changes.is_none() {
                        changes = backend
                            .document_changes(session, path.clone(), watch_id.clone())
                            .await
                            .ok();
                    }
                    // The document is the driven Agent's, so a peer's file is
                    // read from the peer rather than from here.
                    let result = read_document(&backend, session, path.clone(), previous).await;
                    let result = match result {
                        Ok((fingerprint, Some(content))) => {
                            previous = Some(fingerprint);
                            Ok(content)
                        }
                        Ok((_, None)) => {
                            wait_for_change(&mut changes).await;
                            continue;
                        }
                        Err(e) => {
                            previous = None;
                            Err(e)
                        }
                    };
                    send(&tx, FileUpdate::Document { request, result });
                    wait_for_change(&mut changes).await;
                }
            })
            .abort_handle()
    }
}

async fn wait_for_change(changes: &mut Option<watch::Receiver<()>>) {
    if let Some(updates) = changes {
        if updates.changed().await.is_ok() {
            return;
        }
        *changes = None;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
}

type DocumentRead = (u64, Option<(PathBuf, DocumentContent)>);

async fn read_document(
    backend: &Arc<dyn super::backend::AgentBackend>,
    session: Option<AgentSessionId>,
    path: PathBuf,
    previous: Option<u64>,
) -> Result<DocumentRead, String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let (resolved, bytes) = backend.read_document(session, path).await?;
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    let fingerprint = hash.finish();
    if previous == Some(fingerprint) {
        return Ok((fingerprint, None));
    }
    let content = DocumentContent::decode(bytes, &resolved)?;
    Ok((fingerprint, Some((resolved, content))))
}

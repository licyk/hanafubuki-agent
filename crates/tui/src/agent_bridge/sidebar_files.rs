//! Filesystem and paginated transcript reads happen off the UI thread.
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent::{
    AgentHandle, AgentHistorySortDirection, AgentSessionId, AgentTranscriptPageRequest, PathKey,
};
use tokio::sync::watch;

use super::AgentBridge;
use crate::app::WorkspaceEvent;
use crate::app_event::{AppEvent, AppEventSender};
use crate::sidebar_files::{
    history_references, DocumentContent, FileEntry, FileTarget, FileUpdate,
};

fn send(tx: &AppEventSender, update: FileUpdate) {
    tx.send(AppEvent::Workspace(WorkspaceEvent::Files(Box::new(update))));
}

impl AgentBridge {
    pub(crate) fn sidebar_sender(&self) -> AppEventSender {
        self.app_event_tx.untagged()
    }
    pub(crate) fn sidebar_inventory(&self, request: u64) -> watch::Sender<()> {
        let session = self.session_id();
        let tx = self.app_event_tx.untagged();
        let agent = self.agent.clone();
        let (changed, mut changes) = watch::channel(());
        let backend = self.backend.clone();
        self.agent.runtime().handle().spawn(async move {
            // The roots are the driven Agent's: a peer's files are listed
            // from the peer, which is where its session's work is.
            let roots = backend.workspace_roots(session).await;
            let (roots, error) = match roots {
                Ok(roots) => (roots, None),
                Err(error) => (vec![], Some(error)),
            };
            let root = roots.first().cloned();
            send(
                &tx,
                FileUpdate::Inventory {
                    request,
                    roots,
                    error,
                },
            );
            let (Some(id), Some(root)) = (session, root) else {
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
                    let reader = agent.clone();
                    let query = AgentTranscriptPageRequest {
                        session_id: id,
                        page_size: super::commands::REPLAYED_ITEMS,
                        cursor,
                        direction: AgentHistorySortDirection::Descending,
                        through_revision,
                    };
                    let result =
                        tokio::task::spawn_blocking(move || reader.read_transcript_page(query))
                            .await;
                    let page = match result
                        .map_err(|e| e.to_string())
                        .and_then(|r| r.map_err(|e| e.to_string()))
                    {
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
                        history_references(item.content, &root, &mut entries, &mut seen, |patch| {
                            agent.preview_patch(patch)
                        });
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
        self.agent.runtime().handle().spawn(async move {
            // The directory is the driven Agent's, so a peer's is listed from
            // the peer.
            let entries = backend.list_directory(session, path).await.map(|entries| {
                entries
                    .into_iter()
                    .map(|(path, directory)| {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        if directory {
                            FileEntry {
                                label: format!("{name}/"),
                                target: FileTarget::Directory(path),
                            }
                        } else {
                            FileEntry {
                                label: name.into_owned(),
                                target: FileTarget::document(path),
                            }
                        }
                    })
                    .collect()
            });
            send(&tx, FileUpdate::Directory { request, entries });
        });
    }

    pub(crate) fn sidebar_document(&self, path: PathBuf, request: u64) -> tokio::task::AbortHandle {
        let tx = self.app_event_tx.untagged();
        let session = self.session_id();
        let agent = self.agent.clone();
        let backend = self.backend.clone();
        self.agent
            .runtime()
            .handle()
            .spawn(async move {
                let (changed, mut changes) = watch::channel(());
                // A peer's document is followed there, over the protocol: its
                // own `notify` subscription reports the change back.
                // A peer's watch ends with this task, which the sidebar
                // aborts when it shows another document.
                let mut watched_peer = None;
                let watch = if backend.is_remote() {
                    let watch_id = format!("sidebar-{request}-{}", path.display());
                    let following = backend
                        .watch_document(session, path.clone(), watch_id.clone())
                        .await
                        .is_ok();
                    if following {
                        watched_peer = Some(watch_id);
                    }
                    following
                } else {
                    let watch_agent = agent.clone();
                    let watch_path = path.clone();
                    tokio::task::spawn_blocking(move || {
                        watch_agent.watch_workspace_document(session, &watch_path, move || {
                            changed.send_replace(());
                        })
                    })
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .is_some()
                };
                // Held by the task: dropping it (an abort included)
                // withdraws the peer's watch.
                let _withdraw = WithdrawOnDrop {
                    backend: backend.clone(),
                    agent: agent.clone(),
                    watch_id: watched_peer,
                };
                let mut previous = None;
                loop {
                    // The document is the driven Agent's, so a peer's file is
                    // read from the peer rather than from here.
                    let result = read_document(&backend, session, path.clone(), previous).await;
                    let result = match result {
                        Ok((fingerprint, Some(content))) => {
                            previous = Some(fingerprint);
                            Ok(content)
                        }
                        Ok((_, None)) => {
                            wait_for_change(&mut changes, watch).await;
                            continue;
                        }
                        Err(e) => {
                            previous = None;
                            Err(e)
                        }
                    };
                    send(&tx, FileUpdate::Document { request, result });
                    wait_for_change(&mut changes, watch).await;
                }
            })
            .abort_handle()
    }
}

/// A peer's watch is withdrawn when the task that made it ends, which an
/// abort does without running any code of its own.
struct WithdrawOnDrop {
    backend: Arc<dyn super::backend::AgentBackend>,
    agent: AgentHandle,
    watch_id: Option<String>,
}

impl Drop for WithdrawOnDrop {
    fn drop(&mut self) {
        let Some(watch_id) = self.watch_id.take() else {
            return;
        };
        let backend = self.backend.clone();
        let _ = super::workspace::block_on_backend(&self.agent, move || async move {
            backend.unwatch_document(watch_id).await
        });
    }
}

async fn wait_for_change(changes: &mut watch::Receiver<()>, watching: bool) {
    if watching {
        let _ = changes.changed().await;
    } else {
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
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

// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).
// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! A picker has one outstanding request. Changing the query invalidates
//! that read without queuing every intermediate search on the server.

use super::{
    AgentSessionLifecycle, AgentSessionListRequest, AgentSessionPage, ArchiveRequest, DateTime,
    ResumePicker, Row, SessionFilter, LOAD_NEAR_THRESHOLD, PAGE_SIZE,
};
use uuid::Uuid;

pub(super) struct Pending {
    token: Uuid,
    writing: bool,
    pub(super) stale: bool,
}

pub(crate) enum Request {
    Directory,
    Page(AgentSessionListRequest),
    Archive(ArchiveRequest),
}

pub(crate) enum Reply {
    Directory(Result<Option<String>, String>),
    Page(Result<AgentSessionPage, String>),
    Archived(ArchiveRequest, Result<(), String>),
}

impl ResumePicker {
    /// The page the picker needs next: the first one of its query, or the
    /// next one while the selection nears the end of what is loaded or the
    /// rows do not fill the list. `None` when nothing more is needed.
    pub(crate) fn page_request(&self) -> Option<AgentSessionListRequest> {
        if self.error.is_some() {
            return None;
        }
        let cursor = if self.loaded {
            let cursor = self.next_cursor.clone()?;
            let remaining = self.rows.len().saturating_sub(self.selected + 1);
            let unfilled = self.rows.len() < self.view_rows.unwrap_or(PAGE_SIZE);
            if remaining > LOAD_NEAR_THRESHOLD && !unfilled {
                return None;
            }
            Some(cursor)
        } else {
            None
        };
        let lifecycle = if self.archived {
            AgentSessionLifecycle::Archived
        } else {
            AgentSessionLifecycle::Available
        };
        Some(AgentSessionListRequest {
            page_size: PAGE_SIZE,
            cursor,
            lifecycle,
            search: (!self.query.is_empty()).then(|| self.query.clone()),
            cwd: match self.filter {
                SessionFilter::Cwd => self.filter_cwd.clone(),
                SessionFilter::All => None,
            },
            ..AgentSessionListRequest::default()
        })
    }

    pub(crate) fn ingest_page(&mut self, page: Result<AgentSessionPage, String>) {
        let page = match page {
            Ok(page) => page,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        self.loaded = true;
        self.next_cursor = page.next_cursor;
        self.rows.extend(page.sessions.into_iter().map(|session| {
            Row {
                session_id: session.session_id,
                preview: session
                    .title
                    .map(|title| title.value)
                    .unwrap_or_else(|| "(untitled)".to_string()),
                updated_at: i64::try_from(session.updated_at)
                    .ok()
                    .and_then(DateTime::from_timestamp_millis),
                cwd: session.cwd,
                branch: session.branch,
            }
        }));
        self.ensure_selected_visible();
    }

    pub(crate) fn resolve_directory(mut self) -> Self {
        self.filter = super::SessionFilter::Cwd;
        self.resolve_directory = true;
        self
    }

    pub(crate) fn workspace_changed(&mut self, current: Option<super::AgentSessionId>) {
        if !self.writing() {
            self.pending = None;
        }
        self.current = current;
        self.filter_cwd = None;
        self.resolve_directory = true;
        self.start_over();
    }

    pub(crate) fn next_request(&mut self) -> Option<(Uuid, Request)> {
        if self.pending.is_some() {
            return None;
        }
        let request = match self.take_archive_request() {
            Some(change) => Request::Archive(change),
            None if self.resolve_directory && self.error.is_none() => Request::Directory,
            None => Request::Page(self.page_request()?),
        };
        let token = Uuid::new_v4();
        self.pending = Some(Pending {
            token,
            writing: matches!(request, Request::Archive(_)),
            stale: false,
        });
        Some((token, request))
    }

    pub(super) fn writing(&self) -> bool {
        self.archive_request.is_some() || self.pending.as_ref().is_some_and(|p| p.writing)
    }

    pub(crate) fn receive(&mut self, token: Uuid, result: Reply) {
        let Some(pending) = self.pending.take_if(|p| p.token == token) else {
            return;
        };
        match result {
            Reply::Directory(directory) => {
                self.resolve_directory = directory.is_err();
                match directory {
                    Ok(cwd) => {
                        self.filter_cwd = cwd;
                        if self.filter_cwd.is_none() {
                            self.filter = super::SessionFilter::All;
                        }
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            Reply::Page(page) if !pending.stale && !self.writing() => self.ingest_page(page),
            Reply::Page(_) => {}
            Reply::Archived(request, result) => {
                if result.is_ok() {
                    self.start_over();
                }
                if !pending.stale {
                    self.archive_done(request.session_id, result);
                } else if let Err(error) = result {
                    self.notice = Some(error);
                }
            }
        }
    }
}

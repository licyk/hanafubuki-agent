//! The command center's reads, made off the interface's loop on a thread of
//! its own while the center is open: the pages of sessions, a session's
//! children and the start and end of a session's latest exchange, each a
//! [`CenterJob`] answered with a [`CenterRead`]. Between jobs the thread
//! watches the sessions the Agent holds ([`WATCH_INTERVAL`], four times a
//! second): their revision, an approval or a question each waits on and
//! what each is doing, sent as [`CenterRead::Live`] when any of it changed,
//! from which the center knows what to read again.
//!
//! The facade has no event stream for every session, so the watch reads the
//! Agent's sessions as they are, as the subagents' watch reads theirs; it
//! touches no store.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};

use std::time::{Duration, Instant};

use hanafubuki_agent_session_types::{
    AgentHistorySortDirection, AgentSessionId, AgentSessionListRequest, AgentSessionSummary,
    AgentTranscriptPageRequest, ConversationItem,
};

use super::AgentBridge;
use crate::app::WorkspaceEvent;
use crate::app_event::{AppEvent, AppEventSender};

/// How often the watch reads the sessions the Agent holds.
const WATCH_INTERVAL: Duration = Duration::from_millis(250);
/// The items read back from a session's end for its latest exchange.
const EXCHANGE_ITEMS: usize = 64;
/// The characters a preview keeps.
const PREVIEW_CHARS: usize = 512;

/// A read the center asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CenterJob {
    /// The sessions from the first page on, until `wanted` are read.
    Roots {
        epoch: u64,
        request: AgentSessionListRequest,
        wanted: usize,
    },
    Children {
        epoch: u64,
        parent: AgentSessionId,
        request: AgentSessionListRequest,
    },
    /// The session's latest prompt and answer.
    Exchange(AgentSessionId),
}

/// What a read found, or what the watch saw.
#[derive(Debug)]
pub(crate) enum CenterRead {
    Roots {
        epoch: u64,
        read: Result<RootsRead, String>,
    },
    Children {
        epoch: u64,
        parent: AgentSessionId,
        read: Result<Vec<AgentSessionSummary>, String>,
    },
    Exchange {
        session_id: AgentSessionId,
        exchange: Exchange,
    },
    /// The sessions the Agent holds, by id.
    Live(Vec<LiveSession>),
    Failed(String),
    ExchangeFailed {
        session_id: AgentSessionId,
        error: String,
    },
}

#[derive(Debug)]
pub(crate) struct RootsRead {
    pub(crate) places:
        std::collections::HashMap<String, hanafubuki_agent_client_types::AgentProjectGroup>,
    pub(crate) sessions: Vec<AgentSessionSummary>,
    /// More pages follow.
    pub(crate) more: bool,
}

/// The start and end of a session's latest exchange; none where the items
/// read hold none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Exchange {
    pub(crate) prompt: Option<String>,
    pub(crate) answer: Option<String>,
}

pub(crate) use hanafubuki_agent_client_types::{
    AgentLiveSession as LiveSession, AgentWaiting as Waiting,
};

/// The reads' thread, which ends when this is dropped.
pub(crate) struct CenterReader {
    jobs: Sender<CenterJob>,
}

impl CenterReader {
    pub(crate) fn send(&self, job: CenterJob) {
        let _ = self.jobs.send(job);
    }
}

impl AgentBridge {
    /// Starts the command center's reads; `app_event_tx` takes the answers.
    pub(crate) fn center_reader(&self, app_event_tx: AppEventSender) -> CenterReader {
        let (jobs, receiver) = channel();
        let runtime = self.io.handle().clone();
        let backend = self.backend.clone();
        std::thread::spawn(move || run(&runtime, backend.as_ref(), &receiver, &app_event_tx));
        CenterReader { jobs }
    }
}

fn run(
    runtime: &tokio::runtime::Handle,
    backend: &dyn super::backend::AgentBackend,
    jobs: &Receiver<CenterJob>,
    app_event_tx: &AppEventSender,
) {
    let mut last = None;
    let mut next_watch = Instant::now();
    loop {
        let wait = next_watch.saturating_duration_since(Instant::now());
        match jobs.recv_timeout(wait) {
            Ok(job) => send(app_event_tx, runtime.block_on(read(backend, job))),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if Instant::now() < next_watch {
            continue;
        }
        next_watch = Instant::now() + WATCH_INTERVAL;
        let live = runtime.block_on(backend.live_session_summaries());
        if last.as_ref() != Some(&live) {
            let update = match &live {
                Ok(rows) => CenterRead::Live(rows.clone()),
                Err(error) => CenterRead::Failed(error.clone()),
            };
            send(app_event_tx, update);
            last = Some(live);
        }
    }
}

fn send(app_event_tx: &AppEventSender, read: CenterRead) {
    let event = WorkspaceEvent::AgentsCenter(Box::new(read));
    app_event_tx.send(AppEvent::Workspace(event));
}

async fn read(backend: &dyn super::backend::AgentBackend, job: CenterJob) -> CenterRead {
    match job {
        CenterJob::Roots {
            epoch,
            request,
            wanted,
        } => CenterRead::Roots {
            epoch,
            read: read_roots(backend, request, wanted).await,
        },
        CenterJob::Children {
            epoch,
            parent,
            request,
        } => CenterRead::Children {
            epoch,
            parent,
            read: backend
                .list_sessions(request)
                .await
                .map(|page| page.sessions)
                .map_err(|error| format!("the sessions were not listed: {error}")),
        },
        CenterJob::Exchange(session_id) => match read_exchange(backend, session_id).await {
            Ok(exchange) => CenterRead::Exchange {
                session_id,
                exchange,
            },
            Err(error) => CenterRead::ExchangeFailed { session_id, error },
        },
    }
}

async fn read_roots(
    backend: &dyn super::backend::AgentBackend,
    mut request: AgentSessionListRequest,
    wanted: usize,
) -> Result<RootsRead, String> {
    let mut places = std::collections::HashMap::new();
    let mut sessions: Vec<AgentSessionSummary> = Vec::new();
    loop {
        let page = backend
            .project_page(request.clone())
            .await
            .map_err(|error| format!("the sessions were not listed: {error}"))?;
        places.extend(page.places);
        let page = page.page;
        sessions.extend(page.sessions);
        let Some(cursor) = page.next_cursor else {
            return Ok(RootsRead {
                places,
                sessions,
                more: false,
            });
        };
        if sessions.len() >= wanted {
            return Ok(RootsRead {
                places,
                sessions,
                more: true,
            });
        }
        request.cursor = Some(cursor);
    }
}

/// The latest message you sent and the latest answer, among the session's
/// last items; a failed read reads as neither.
async fn read_exchange(
    backend: &dyn super::backend::AgentBackend,
    session_id: AgentSessionId,
) -> Result<Exchange, String> {
    let request = AgentTranscriptPageRequest {
        session_id,
        page_size: EXCHANGE_ITEMS,
        cursor: None,
        direction: AgentHistorySortDirection::Descending,
        through_revision: None,
    };
    let page = backend.transcript_page(request).await?;
    let mut exchange = Exchange::default();
    for item in page.items {
        match item.content {
            ConversationItem::UserMessage { text, .. } if exchange.prompt.is_none() => {
                exchange.prompt = preview(&text);
            }
            ConversationItem::AssistantMessage { text, .. } if exchange.answer.is_none() => {
                exchange.answer = preview(&text);
            }
            _ => {}
        }
    }
    Ok(exchange)
}

/// `text` as a preview: its first characters, without control characters
/// but its line breaks; none when it is blank.
fn preview(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .filter(|character| !character.is_control() || *character == '\n')
        .take(PREVIEW_CHARS)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

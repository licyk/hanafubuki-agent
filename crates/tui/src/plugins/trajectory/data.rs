use super::*;

/// A short tail covers roughly a screen of steps even with checkpoint-only
/// records between them. The server may shrink the page to fit the transport.
const PAGE: usize = 48;

pub(super) struct Read {
    query: TrajectoryPageRequest,
    kind: Kind,
}
enum Kind {
    Find,
    Tail,
    Earlier,
    /// More than a page arrived while the client was away.
    Gap(Vec<Entry>),
}

impl View {
    pub(super) fn tail(&mut self) {
        if self.loading.is_some() {
            self.invalidate();
            return;
        }
        self.refresh = false;
        let mut query = TrajectoryPageRequest::latest(self.client.session, PAGE);
        // Re-read the current step, including its pending calls and the
        // last snapshot, instead of fetching the entire screen on each event.
        if !self.items_only {
            for entry in self.entries.iter().rev() {
                if entry.row.key.source != self.client.session {
                    break;
                }
                query.from_ordinal = Some(entry.row.key.ordinal);
                if matches!(
                    entry.row.kind,
                    RowKind::TurnEnd | RowKind::Turn | RowKind::Request | RowKind::Shell
                ) {
                    break;
                }
            }
        }
        self.load(query, Kind::Tail);
    }

    pub(super) fn find(&mut self, text: String) {
        let mut query = TrajectoryPageRequest::latest(self.client.session, PAGE);
        query.search = Some(text);
        self.load(query, Kind::Find);
    }

    pub(super) fn earlier(&mut self) {
        if self.loading.is_none() {
            if let Some(older) = self.older.clone() {
                self.load(older, Kind::Earlier);
            }
        }
    }

    fn load(&mut self, query: TrajectoryPageRequest, kind: Kind) {
        self.error = None;
        let id = Uuid::new_v4();
        let tx = self.client.events.clone();
        let backend = self.client.backend.clone();
        let request = query.clone();
        let abort = self
            .client
            .io
            .spawn(async move {
                let reply = backend.trajectory_page(request).await;
                tx.send(AppEvent::Trajectory(Box::new(Event::Page(id, reply))));
            })
            .abort_handle();
        self.loading = Some(Pending {
            id,
            abort,
            query: Read { query, kind },
        });
    }

    pub(super) fn page_received(
        &mut self,
        id: Uuid,
        result: Result<Option<TrajectoryPage>, String>,
    ) {
        if self.loading.as_ref().is_none_or(|p| p.id != id) {
            return;
        }
        let Some(mut read) = self.loading.take() else {
            return;
        };
        let page = match result {
            Ok(Some(page)) => page,
            Ok(None) => {
                self.unavailable = true;
                return;
            }
            Err(error) => {
                self.jump = None;
                self.notice = None;
                self.error = Some(error);
                return;
            }
        };
        self.recording = page.recording;
        self.items_only = page.items_only;
        self.omitted |= page.record_omitted;
        if matches!(read.query.kind, Kind::Tail) {
            self.live = page.live;
        }
        let key = self.key();
        let inspecting = self
            .detail
            .as_ref()
            .and_then(|d| Some((d.section, self.selected_entry()?.row.clone())));
        let mut query = read.query.query.clone();
        query.history.through_revision = Some(page.through_revision);
        query.end_ordinal = page.end_ordinal;
        query.history.page_size = page.page_size;
        let page_query = Arc::new(query.clone());
        let mut batch: Vec<_> = page
            .rows
            .into_iter()
            .map(|row| Entry {
                children: false,
                parent: None,
                row,
                page: page_query.clone(),
            })
            .collect();
        let older = page.older_cursor.map(|cursor| {
            query.from_ordinal = None;
            query.history.cursor = Some(cursor);
            query.history.page_size = PAGE;
            query
        });
        if matches!(read.query.kind, Kind::Find) {
            self.entries.clear();
            self.visible.clear();
            self.selected = 0;
            self.top = 0;
        }
        let first = self.entries.is_empty();
        if matches!(read.query.kind, Kind::Earlier) || first {
            self.older = older;
            let empty = batch.is_empty();
            batch.append(&mut self.entries);
            self.entries = batch;
            if empty && self.older.is_some() {
                if self.entries.is_empty() {
                    self.timeline.rebuild(&self.entries, self.live.as_ref());
                }
                self.earlier();
                return;
            }
        } else {
            if let Kind::Gap(pending) = &mut read.query.kind {
                batch.append(pending);
            }
            let overlap = batch.first().and_then(|next| {
                self.entries
                    .iter()
                    .rposition(|old| old.row.key == next.row.key)
            });
            if let Some(at) = overlap {
                self.entries.truncate(at);
                if at == 0 {
                    self.older = older;
                }
            } else if let Some(older) = older {
                self.load(older, Kind::Gap(batch));
                return;
            } else {
                self.entries.clear();
                self.older = None;
            }
            self.entries.append(&mut batch);
        }
        self.link();
        self.timeline.rebuild(&self.entries, self.live.as_ref());
        self.reindex(key);
        if let Some((section, before)) = inspecting {
            match self.selected_entry() {
                Some(entry) if entry.row.key == before.key => {
                    if before != entry.row {
                        self.inspect(section, 0);
                    }
                }
                _ => self.detail = None,
            }
        }
        self.search_page(page.matches);
        self.resume_jump();
        if key != self.key() {
            self.press.cancel();
            self.layout.targets.clear();
        }
        self.load_more_for_tab();
    }
}

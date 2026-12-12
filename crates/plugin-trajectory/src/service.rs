use hanafubuki_agent_contracts::{BlockingService, MeasurementRegistry, Register};
use hanafubuki_agent_session_types::trajectory::{
    DetailSection, LiveTurn, RowKind, TrajectoryDetail, TrajectoryDetailRequest, TrajectoryKey,
    TrajectoryPage, TrajectoryPageRequest, TrajectoryRow,
};
use hanafubuki_agent_session_types::{AgentError, AgentRevision};
use kardia_core::{Context, Inject, PluginDef, Service};
use std::sync::Arc;

pub const DEFAULT_RECORD_MEASUREMENTS: bool = true;
pub const TRAJECTORY_PLUGIN: &str = "trajectory";

/// The host owns visibility and presentation. This port cannot change a
/// session, invoke a model, read a path or access the provider's replay.
pub trait TrajectoryReadPort: Send + Sync {
    fn read(
        &self,
        request: &TrajectoryPageRequest,
        selected: Option<TrajectoryKey>,
    ) -> Result<Facts, AgentError>;
    fn tool(
        &self,
        request: &TrajectoryPageRequest,
        entry: &mut Fact,
    ) -> Result<Option<hanafubuki_agent_session_types::AgentToolCallDisplay>, AgentError>;
    fn image(
        &self,
        session: hanafubuki_agent_session_types::AgentSessionId,
        image: &hanafubuki_agent_session_types::AgentImageAttachmentRef,
    ) -> Result<String, AgentError>;
}

pub struct Facts {
    pub revision: AgentRevision,
    pub end: Option<u64>,
    pub older: Option<String>,
    pub newer: Option<String>,
    pub live: Option<LiveTurn>,
    pub items_only: bool,
    pub entries: Vec<Fact>,
}

pub struct Fact {
    pub row: TrajectoryRow,
    pub input: String,
    pub output: String,
}

pub fn trajectory_plugin(reader: Arc<dyn TrajectoryReadPort>) -> PluginDef {
    PluginDef::new(move |ctx: Context, options: serde_json::Value| {
        let reader = reader.clone();
        async move {
            let recording = options
                .get("recordMeasurements")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(DEFAULT_RECORD_MEASUREMENTS);
            if recording {
                ctx.get::<MeasurementRegistry>()?.register(())?;
            }
            let blocking = ctx.get::<BlockingService>()?.arc().clone();
            ctx.provide_arc_as(
                TRAJECTORY_PLUGIN,
                Arc::new(TrajectoryService {
                    reader,
                    blocking,
                    recording,
                }),
            )?;
            Ok(())
        }
    })
    .name(TRAJECTORY_PLUGIN)
    .provides([TRAJECTORY_PLUGIN])
    .inject(
        Inject::new()
            .with(BlockingService::NAME)
            .with(MeasurementRegistry::NAME),
    )
}

pub struct TrajectoryService {
    reader: Arc<dyn TrajectoryReadPort>,
    blocking: Arc<BlockingService>,
    recording: bool,
}

impl TrajectoryService {
    pub async fn page(&self, request: TrajectoryPageRequest) -> Result<TrajectoryPage, AgentError> {
        let reader = self.reader.clone();
        let recording = self.recording;
        self.blocking
            .run("trajectory page", move || {
                let facts = reader.read(&request, None)?;
                Ok(project(
                    facts,
                    request.history.session_id,
                    request.search.as_deref(),
                    recording,
                    request.history.page_size,
                ))
            })
            .await
            .map_err(|e| AgentError::Internal(e.to_string()))?
    }

    pub async fn detail(
        &self,
        request: TrajectoryDetailRequest,
    ) -> Result<TrajectoryDetail, AgentError> {
        let reader = self.reader.clone();
        self.blocking
            .run("trajectory detail", move || {
                if request.page.history.through_revision.is_none() {
                    return Err(AgentError::InvalidInput(
                        "trajectory detail needs the page revision".into(),
                    ));
                }
                let facts = reader.read(&request.page, Some(request.key))?;
                let index = facts
                    .entries
                    .iter()
                    .position(|x| x.row.key == request.key)
                    .ok_or_else(|| {
                        AgentError::InvalidInput("the trajectory row is outside this page".into())
                    })?;
                let changes = if request.section == DetailSection::Changes {
                    super::changes::explain(reader.as_ref(), &request, &facts, index)?
                } else {
                    String::new()
                };
                let mut entry = facts
                    .entries
                    .into_iter()
                    .nth(index)
                    .ok_or(AgentError::StaleRevision)?;
                let mut image = None;
                let display = if matches!(entry.row.kind, RowKind::Tool | RowKind::Result)
                    && !matches!(request.section, DetailSection::Image(_))
                {
                    reader.tool(&request.page, &mut entry)?
                } else {
                    None
                };
                let text = match request.section {
                    DetailSection::Image(index) => {
                        let reference = entry.row.images.get(index).ok_or_else(|| {
                            AgentError::InvalidInput("attachment not present on this row".into())
                        })?;
                        image = Some(reader.image(request.page.history.session_id, reference)?);
                        String::new()
                    }
                    DetailSection::Input => entry.input,
                    DetailSection::Output => entry.output,
                    DetailSection::Changes => changes,
                    DetailSection::Overview => [entry.row.label, entry.input, entry.output]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                };
                // One text chunk fits the image transport's 3 MiB budget even
                // when every byte needs JSON's six-byte control escape.
                let remaining = text
                    .get(request.offset..)
                    .ok_or_else(|| AgentError::InvalidInput("invalid detail offset".into()))?;
                let end = remaining.floor_char_boundary(3 * 1024 * 1024 / 6);
                Ok(TrajectoryDetail {
                    key: request.key,
                    display: display.filter(|d| {
                        request.offset == 0
                            && end == remaining.len()
                            && matches!(
                                request.section,
                                DetailSection::Overview | DetailSection::Output
                            )
                            && serde_json::to_vec(d)
                                .is_ok_and(|bytes| bytes.len() <= 3 * 1024 * 1024)
                    }),
                    image,
                    text: remaining[..end].to_owned(),
                    next_offset: (end < remaining.len()).then_some(request.offset + end),
                    truncated: entry.row.truncated,
                })
            })
            .await
            .map_err(|e| AgentError::Internal(e.to_string()))?
    }
}

fn project(
    mut facts: Facts,
    session: hanafubuki_agent_session_types::AgentSessionId,
    search: Option<&str>,
    recording: bool,
    page_size: usize,
) -> TrajectoryPage {
    let needle = search
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let mut matches = Vec::new();
    let mut rows: Vec<TrajectoryRow> = Vec::with_capacity(facts.entries.len());
    let mut previous_request: Option<usize> = None;
    for Fact {
        mut row,
        input,
        output,
    } in facts.entries
    {
        if let Some(needle) = &needle {
            if [&row.label, &input, &output]
                .iter()
                .any(|s| s.to_lowercase().contains(needle))
            {
                matches.push(row.key);
            }
        }
        if row.preview.is_empty() && row.kind != RowKind::Result {
            let text = if input.is_empty() { &output } else { &input };
            // A single terminal line. Full text is reserved for detail.
            row.preview = text
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(120)
                .collect();
        }
        if let Some(request) = &row.request {
            if let Some(index) = previous_request {
                if let Some(previous) = rows[index].request.as_deref() {
                    row.difference = Some(request.difference(previous));
                }
            }
            previous_request = Some(rows.len());
        }
        if row.kind == RowKind::Result {
            for call in rows.iter_mut().rev() {
                if call.status.is_none() && call.attach_result(&mut row) {
                    break;
                }
            }
        }
        rows.push(row);
    }
    // The history read may already include a response that was streaming
    // when the live snapshot was taken. Committed rows take precedence.
    if let Some(live) = &mut facts.live {
        for row in rows
            .iter_mut()
            .rev()
            .filter(|row| row.key.source == session && row.turn == Some(live.turn))
        {
            if row.kind == RowKind::TurnEnd {
                facts.live = None;
                break;
            }
            if row.step != Some(live.step) {
                continue;
            }
            if let (Some(writing), Some(committed)) = (&live.request, &row.request) {
                if writing.generation == committed.generation
                    && writing.attempt == committed.attempt
                {
                    live.request = None;
                }
            }
            if row.kind == RowKind::Tool && row.status.is_none() {
                if let Some(call) = live
                    .calls
                    .iter()
                    .find(|c| Some(&c.call_id) == row.call_id.as_ref())
                {
                    row.status = Some(call.status);
                    row.started_ms = Some(call.started_ms);
                    row.elapsed_ms = call.elapsed_ms;
                }
            }
        }
    }
    TrajectoryPage {
        page_size,
        record_omitted: false,
        through_revision: facts.revision,
        end_ordinal: facts.end,
        older_cursor: facts.older,
        newer_cursor: facts.newer,
        live: facts.live,
        recording,
        items_only: facts.items_only,
        rows,
        matches,
    }
}

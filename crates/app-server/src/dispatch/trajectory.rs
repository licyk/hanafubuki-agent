//! Both trajectory methods are session reads. A source key names a row
//! within this session's visible history and never grants another session.
use super::*;
use crate::transport::websocket::MAX_FRAME_BYTES;
use hanafubuki_agent::trajectory::{TrajectoryDetailRequest, TrajectoryPageRequest};
use hanafubuki_agent::AgentError;
use hanafubuki_agent_app_server_protocol::{error::FEATURE_UNAVAILABLE, RequestId};

enum Read {
    Page(TrajectoryPageRequest),
    Detail(TrajectoryDetailRequest),
}

impl AppServer {
    pub(super) fn notify_trajectory_change(&mut self) {
        let enabled = self.agent.trajectory_available();
        if enabled != self.trajectory_enabled {
            self.trajectory_enabled = enabled;
            if let Some(outbound) = &self.outbound {
                let _ = outbound.send(Frame::notification(
                    method::METHOD_TRAJECTORY_CHANGED,
                    Some(serde_json::json!({ "enabled": enabled })),
                ));
            }
        }
    }

    pub(super) fn trajectory(
        &self,
        id: RequestId,
        method: &str,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let query = match method {
            method::METHOD_SESSION_TRAJECTORY_PAGE => Read::Page(decode(params)?),
            method::METHOD_SESSION_TRAJECTORY_DETAIL => Read::Detail(decode(params)?),
            _ => return Err(RpcError::method_not_found(method)),
        };
        let session = match &query {
            Read::Page(p) => p.history.session_id,
            Read::Detail(p) => p.page.history.session_id,
        };
        self.known(session.value())?;
        let agent = self.agent.clone();
        let routes = self.routes.clone();
        let owner = self.connection;
        self.spawn_work(id.clone(), async move {
            let answer = match query {
                Read::Page(page) => page_response(&agent, id, page).await?,
                Read::Detail(detail) => {
                    to_value(agent.trajectory_detail(detail).await.map_err(read_error)?)?
                }
            };
            if !routes
                .route(session.value())
                .is_some_and(|(_, current)| current == owner)
            {
                return Err(RpcError::invalid_params(
                    "sessionId",
                    "this connection no longer controls the session",
                ));
            }
            Ok(answer)
        })
    }
}

fn read_error(error: AgentError) -> RpcError {
    match error {
        AgentError::FeatureUnavailable { .. } => {
            RpcError::new(FEATURE_UNAVAILABLE, "The trajectory plugin is unavailable.")
        }
        AgentError::InvalidInput(message) => RpcError::invalid_params("trajectory", message),
        AgentError::StaleRevision => {
            RpcError::invalid_params("throughRevision", "trajectory page expired")
        }
        other => RpcError::internal(other.to_string()),
    }
}

async fn page_response(
    agent: &AgentApplicationService,
    id: RequestId,
    mut query: TrajectoryPageRequest,
) -> Result<Value, RpcError> {
    let overhead = Frame::response(id, Value::Null)
        .to_line()
        .map_err(|e| RpcError::internal(e.to_string()))?
        .len()
        - "null".len();
    let fits = |page: &hanafubuki_agent::trajectory::TrajectoryPage| -> Result<bool, RpcError> {
        Ok(serde_json::to_vec(page)
            .map_err(|e| RpcError::internal(e.to_string()))?
            .len()
            + overhead
            <= MAX_FRAME_BYTES)
    };
    loop {
        let mut page = agent
            .trajectory_page(query.clone())
            .await
            .map_err(read_error)?;
        if fits(&page)? {
            return to_value(page);
        }
        if query.history.page_size > 1 {
            query.history.page_size /= 2;
            query.history.through_revision = Some(page.through_revision);
            query.end_ordinal = page.end_ordinal;
            continue;
        }
        // One record can contain a large dynamic tool catalog or many
        // results. Preserve navigation, totals and detail keys on overflow.
        for row in &mut page.rows {
            if let Some(sample) = &mut row.request {
                sample.changes = None;
                sample.composition = None;
            }
            row.preview.clear();
            row.truncated = true;
            row.images.clear();
            row.difference = None;
        }
        if let Some(sample) = page.live.as_mut().and_then(|l| l.request.as_mut()) {
            sample.changes = None;
            sample.composition = None;
        }
        if !fits(&page)? {
            // Still return both physical cursors, so another page can
            // always be reached even if one record exceeds the transport.
            page.rows.clear();
            page.matches.clear();
            page.record_omitted = true;
        }
        return to_value(page);
    }
}

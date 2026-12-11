#[cfg(test)]
use super::Local;
use super::{AgentBackend, BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::{method, payload::ToolDisplayParams};
use hanafubuki_agent_client_types::AgentPresentedPage;
use hanafubuki_agent_session_types::{
    AgentSessionId, AgentToolCallDisplay, AgentTranscriptPageRequest, AgentTurnId,
};
pub trait PresentationBackend {
    fn file_references(
        &self,
        request: AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentFileReferencePage>;
    fn presented_page(
        &self,
        request: AgentTranscriptPageRequest,
        side: bool,
    ) -> BackendFuture<'_, AgentPresentedPage>;
    fn tool_display(
        &self,
        id: AgentSessionId,
        turn: Option<AgentTurnId>,
        call: String,
    ) -> BackendFuture<'_, Option<AgentToolCallDisplay>>;
}
#[cfg(test)]
impl PresentationBackend for Local {
    fn file_references(
        &self,
        request: AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentFileReferencePage> {
        Box::pin(async move { self.agent.file_references(request) })
    }
    fn presented_page(
        &self,
        request: AgentTranscriptPageRequest,
        side: bool,
    ) -> BackendFuture<'_, AgentPresentedPage> {
        Box::pin(async move {
            let id = request.session_id;
            let older = request.cursor.is_some();
            let page = self
                .agent
                .read_transcript_page(request)
                .map_err(|e| e.to_string())?;
            self.agent
                .present_transcript_page(id, page, side, older)
                .map_err(|e| e.to_string())
        })
    }
    fn tool_display(
        &self,
        id: AgentSessionId,
        turn: Option<AgentTurnId>,
        call: String,
    ) -> BackendFuture<'_, Option<AgentToolCallDisplay>> {
        Box::pin(async move {
            self.agent
                .tool_display_at(id, turn, &call, None)
                .map(|found| found.map(|(_, display)| display))
                .map_err(|e| e.to_string())
        })
    }
}
impl PresentationBackend for Remote {
    fn file_references(
        &self,
        mut request: AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentFileReferencePage> {
        Box::pin(async move {
            request.session_id = AgentSessionId::new(self.peer_of(request.session_id)?);
            self.service
                .request(method::METHOD_HISTORY_FILE_REFERENCES, &request)
                .await
        })
    }
    fn presented_page(
        &self,
        mut request: AgentTranscriptPageRequest,
        _side: bool,
    ) -> BackendFuture<'_, AgentPresentedPage> {
        Box::pin(async move {
            request.session_id = AgentSessionId::new(self.peer_of(request.session_id)?);
            let wire: serde_json::Value = self
                .service
                .request(method::METHOD_HISTORY_PRESENTED_PAGE, &request)
                .await?;
            let mut page: AgentPresentedPage = serde_json::from_value(wire).map_err(|_| {
                "invalid history/presented-page result: expected items, olderCursor and throughRevision".to_owned()
            })?;
            for entry in &mut page.items {
                use hanafubuki_agent_client_types::AgentTranscriptEntry;
                let source = match entry {
                    AgentTranscriptEntry::Tool {
                        turn: Some((source, _)),
                        ..
                    }
                    | AgentTranscriptEntry::Reasoning {
                        turn: Some((source, _)),
                        ..
                    }
                    | AgentTranscriptEntry::Assistant {
                        turn: Some((source, _)),
                        ..
                    }
                    | AgentTranscriptEntry::TurnTiming { source, .. }
                    | AgentTranscriptEntry::FinalAnswer { source, .. } => source,
                    _ => continue,
                };
                *source = self.display_session_id(*source).value();
            }
            Ok(page)
        })
    }
    fn tool_display(
        &self,
        id: AgentSessionId,
        turn: Option<AgentTurnId>,
        call: String,
    ) -> BackendFuture<'_, Option<AgentToolCallDisplay>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_HISTORY_TOOL_DISPLAY,
                    &ToolDisplayParams {
                        session_id: self.peer_of(id)?,
                        turn_id: turn.map(|t| t.value()),
                        call_id: call,
                    },
                )
                .await
        })
    }
}

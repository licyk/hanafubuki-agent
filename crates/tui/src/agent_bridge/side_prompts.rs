// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

use super::AgentBridge;
use crate::{app::WorkspaceEvent, app_event::AppEvent, user_message::prompt_preview};
use hanafubuki_agent_session_types::AgentSessionId;

impl AgentBridge {
    pub(crate) fn read_side_prompts(&self, parent: AgentSessionId, ids: Vec<AgentSessionId>) {
        let sender = self.app_event_tx.untagged();
        let backend = self.backend.clone();
        self.spawn(async move {
            let mut prompts = Vec::new();
            for id in ids {
                let preview = backend
                    .side_prompt(parent, id)
                    .await?
                    .and_then(|(text, images)| prompt_preview(&text, images));
                prompts.push((id, preview));
            }
            sender.send(AppEvent::Workspace(WorkspaceEvent::SidePrompts(
                parent, prompts,
            )));
            Ok(None)
        });
    }
}

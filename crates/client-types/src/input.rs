use hanafubuki_agent_session_types::AgentTurnAccepted;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum AgentInputState {
    Queued,
    Submitting,
    Started { turn: AgentTurnAccepted },
    Failed { message: String },
    Cancelled,
    Returned,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentInputReceipt {
    pub id: String,
    pub state: AgentInputState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<AgentInputDraft>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentInputDraft {
    pub text: String,
    pub shell: bool,
    pub images: Vec<DesktopAgentImageInput>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopAgentImageInput {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub attachment: Option<hanafubuki_agent_session_types::AgentImageAttachmentRef>,
    pub display_name: String,
    #[serde(default)]
    pub detail: hanafubuki_agent_session_types::AgentImageDetail,
}

//! Operation identities and admission policy for reconnectable session input.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmitInput {
    pub session_id: u64,
    pub operation_id: String,
    pub input: SessionInput,
    #[serde(default)]
    pub when_idle: bool,
    #[serde(default)]
    pub wait_for_admission: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SessionInput {
    Message {
        content_blocks: Vec<crate::ContentBlock>,
    },
    Shell {
        command: String,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputId {
    #[serde(default)]
    pub queued_only: bool,
    pub session_id: u64,
    pub operation_id: String,
}

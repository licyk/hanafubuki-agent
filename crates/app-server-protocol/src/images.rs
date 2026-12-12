//! Session-bound images for prompts and steering. Uploads split before base64 encoding
//! so one chunk and its JSON envelope fit the WebSocket carrier.

use serde::{Deserialize, Serialize};

pub const IMAGE_CHUNK_BYTES: usize = 3 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageDetail {
    Low,
    High,
    #[default]
    Auto,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachment {
    pub attachment_id: String,
    pub source_session_id: u64,
    pub mime_type: String,
    pub byte_length: u64,
    pub width: u32,
    pub height: u32,
    pub display_name: String,
    pub detail: ImageDetail,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_output_index: Option<usize>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "source",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ImageInput {
    Attachment {
        attachment: ImageAttachment,
    },
    Workspace {
        path: String,
        display_name: String,
        #[serde(default)]
        detail: ImageDetail,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagePreviewParams {
    pub session_id: u64,
    pub attachment: ImageAttachment,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageChunk {
    pub session_id: u64,
    pub upload_id: Option<u64>,
    pub offset: usize,
    pub last: bool,
    pub display_name: String,
    #[serde(default)]
    pub detail: ImageDetail,
    pub data: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ImageChunkResult {
    Continue { upload_id: u64 },
    Complete { attachment: ImageAttachment },
}

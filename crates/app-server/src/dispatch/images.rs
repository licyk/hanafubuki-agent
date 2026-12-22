use std::collections::BTreeMap;

use base64::{engine::general_purpose::STANDARD, Engine};
use hanafubuki_agent::{
    AgentApplicationService, AgentImageDetail, AgentSessionId, DesktopAgentImageInput,
    MAXIMUM_SOURCE_IMAGES_BYTES, MAXIMUM_SOURCE_IMAGE_BYTES,
};
use hanafubuki_agent_app_server_protocol::{
    images::{
        ImageAttachment, ImageChunk, ImageChunkResult, ImageDetail, ImageInput, ImagePreviewParams,
    },
    RpcError,
};

#[derive(Default)]
pub(super) struct Uploads {
    next: u64,
    partial: BTreeMap<u64, (AgentSessionId, Vec<u8>)>,
}

impl Uploads {
    pub(super) fn append(
        &mut self,
        agent: &AgentApplicationService,
        session: AgentSessionId,
        chunk: ImageChunk,
    ) -> Result<ImageChunkResult, RpcError> {
        let invalid = |msg| RpcError::invalid_params("image", msg);
        let (id, mut bytes) = match chunk.upload_id {
            Some(id) => {
                let (owner, bytes) = self
                    .partial
                    .remove(&id)
                    .ok_or_else(|| invalid("unknown upload"))?;
                if owner != session {
                    return Err(invalid("upload belongs to another session"));
                }
                (id, bytes)
            }
            None => {
                self.next += 1;
                (self.next, Vec::new())
            }
        };
        if chunk.offset != bytes.len() || chunk.data.is_empty() {
            return Err(invalid("expected a nonempty chunk at the current offset"));
        }
        let data = STANDARD
            .decode(chunk.data)
            .map_err(|_| invalid("invalid base64 image data"))?;
        if !chunk.last
            && data.len() != hanafubuki_agent_app_server_protocol::images::IMAGE_CHUNK_BYTES
        {
            return Err(invalid("expected a full image chunk before the last chunk"));
        }
        let size = bytes.len().saturating_add(data.len());
        if size > MAXIMUM_SOURCE_IMAGE_BYTES
            || size
                + self
                    .partial
                    .values()
                    .map(|(_, bytes)| bytes.len())
                    .sum::<usize>()
                > MAXIMUM_SOURCE_IMAGES_BYTES
        {
            return Err(invalid("upload exceeds the source image byte limit"));
        }
        bytes.extend(data);
        if !chunk.last {
            self.partial.insert(id, (session, bytes));
            return Ok(ImageChunkResult::Continue { upload_id: id });
        }
        let image = agent
            .import_image_bytes(session, bytes, chunk.display_name, detail(chunk.detail))
            .map_err(RpcError::internal)?;
        let attachment = serde_json::from_value(super::to_value(image)?)
            .map_err(|err| RpcError::internal(err.to_string()))?;
        Ok(ImageChunkResult::Complete { attachment })
    }
}

fn detail(value: ImageDetail) -> AgentImageDetail {
    match value {
        ImageDetail::Auto => AgentImageDetail::Auto,
        ImageDetail::High => AgentImageDetail::High,
        ImageDetail::Low => AgentImageDetail::Low,
    }
}

pub(super) fn input(image: ImageInput) -> Result<DesktopAgentImageInput, RpcError> {
    Ok(match image {
        ImageInput::Workspace {
            path,
            display_name,
            detail: value,
        } => DesktopAgentImageInput {
            path: Some(path),
            attachment: None,
            display_name,
            detail: detail(value),
        },
        ImageInput::Attachment { attachment } => {
            let display_name = attachment.display_name.clone();
            let detail = detail(attachment.detail);
            let reference = attachment_ref(attachment)?;
            DesktopAgentImageInput {
                path: None,
                attachment: Some(reference),
                display_name,
                detail,
            }
        }
    })
}

fn attachment_ref(
    attachment: ImageAttachment,
) -> Result<hanafubuki_agent::AgentImageAttachmentRef, RpcError> {
    serde_json::from_value(super::to_value(attachment)?)
        .map_err(|err| RpcError::invalid_params("attachment", err.to_string()))
}

impl super::AppServer {
    pub(super) fn image_preview(
        &self,
        params: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, RpcError> {
        let req: ImagePreviewParams = super::decode(params)?;
        let session = self.known(req.session_id)?;
        let preview = self
            .agent
            .read_image_preview(session, attachment_ref(req.attachment)?)
            .map_err(RpcError::internal)?;
        super::to_value(preview.data_url)
    }

    pub(super) fn image_chunk(
        &mut self,
        params: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, RpcError> {
        let chunk: ImageChunk = super::decode(params)?;
        let session = self.controlled(chunk.session_id)?;
        super::to_value(self.uploads.append(&self.agent, session, chunk)?)
    }
}

//! Upload a local image to a session and return the server's attachment identity.
use base64::{engine::general_purpose::STANDARD, Engine};
use hanafubuki_agent_app_server_protocol::{
    images::{
        ImageAttachment, ImageChunk, ImageChunkResult, ImageDetail, ImagePreviewParams,
        IMAGE_CHUNK_BYTES,
    },
    method::{METHOD_SESSION_IMAGE_CHUNK, METHOD_SESSION_IMAGE_PREVIEW},
};

use super::RemoteAgentService;

impl RemoteAgentService {
    /// Resolve only a staged or inherited image visible to this session.
    pub async fn preview_image(
        &self,
        session_id: u64,
        attachment: ImageAttachment,
    ) -> Result<String, String> {
        self.request(
            METHOD_SESSION_IMAGE_PREVIEW,
            &ImagePreviewParams {
                session_id,
                attachment,
            },
        )
        .await
    }

    pub async fn upload_image(
        &self,
        session_id: u64,
        name: &str,
        detail: ImageDetail,
        bytes: &[u8],
    ) -> Result<ImageAttachment, String> {
        let mut upload_id = None;
        let mut offset = 0;
        for data in bytes.chunks(IMAGE_CHUNK_BYTES) {
            let last = offset + data.len() == bytes.len();
            let chunk = ImageChunk {
                session_id,
                upload_id,
                offset,
                last,
                display_name: name.to_owned(),
                detail,
                data: STANDARD.encode(data),
            };
            match self.request(METHOD_SESSION_IMAGE_CHUNK, &chunk).await? {
                ImageChunkResult::Continue { upload_id: id } if !last => upload_id = Some(id),
                ImageChunkResult::Complete { attachment } if last => return Ok(attachment),
                _ => return Err("unexpected image upload response".into()),
            }
            offset += data.len();
        }
        Err("image upload did not produce an attachment".into())
    }
}

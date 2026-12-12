use hanafubuki_agent_app_server_protocol::images::{ImageDetail, ImageInput};
use hanafubuki_agent_client_types::{MAXIMUM_SOURCE_IMAGES_BYTES, MAXIMUM_SOURCE_IMAGE_BYTES};
use hanafubuki_agent_session_types::MAXIMUM_USER_IMAGES_PER_MESSAGE;
use tokio::io::AsyncReadExt;

use crate::user_message::{ImageSource, MessageImage};

pub(super) fn wire_attachment(
    reference: &hanafubuki_agent_session_types::AgentImageAttachmentRef,
) -> Result<hanafubuki_agent_app_server_protocol::images::ImageAttachment, String> {
    serde_json::from_value(serde_json::to_value(reference).map_err(|err| err.to_string())?)
        .map_err(|err| err.to_string())
}

impl super::Remote {
    pub(in crate::agent_bridge::backend) async fn images(
        &self,
        session: u64,
        images: Vec<MessageImage>,
    ) -> Result<Vec<ImageInput>, String> {
        if images.len() > MAXIMUM_USER_IMAGES_PER_MESSAGE {
            return Err(format!(
                "at most {MAXIMUM_USER_IMAGES_PER_MESSAGE} images may be submitted"
            ));
        }
        let mut total = 0;
        let mut inputs = Vec::with_capacity(images.len());
        for image in images {
            let path = match &image.source {
                ImageSource::File(path) => path,
                ImageSource::Pasted(file) => &file.path,
                ImageSource::Workspace(path) => {
                    inputs.push(ImageInput::Workspace {
                        path: path.to_string_lossy().into_owned(),
                        display_name: image.name,
                        detail: ImageDetail::Auto,
                    });
                    continue;
                }
                ImageSource::Attachment(reference) => {
                    inputs.push(ImageInput::Attachment {
                        attachment: wire_attachment(reference)?,
                    });
                    continue;
                }
            };
            let limit = MAXIMUM_SOURCE_IMAGE_BYTES.min(MAXIMUM_SOURCE_IMAGES_BYTES - total);
            let file = tokio::fs::File::open(path)
                .await
                .map_err(|err| err.to_string())?;
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1)
                .read_to_end(&mut bytes)
                .await
                .map_err(|err| err.to_string())?;
            if bytes.len() > limit {
                return Err("selected images exceed the source byte limit".into());
            }
            total += bytes.len();
            let attachment = self
                .service
                .upload_image(session, &image.name, ImageDetail::Auto, &bytes)
                .await?;
            inputs.push(ImageInput::Attachment { attachment });
        }
        Ok(inputs)
    }
}

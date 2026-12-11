use hanafubuki_agent_contracts::AgentToolDisplay;

/// What an interface shows of one tool call.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolCallDisplay {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<hanafubuki_agent_contracts::extensions::ToolGroupHint>,
    /// From the tool's presenter; `None` without one.
    pub subject: Option<String>,
    /// `None` while the call has no committed output.
    pub display: Option<AgentToolDisplay>,
}

impl AgentToolCallDisplay {
    /// Restore media sizes from references without reading image files for display.
    pub fn with_image_attachments(mut self, images: &[crate::AgentImageAttachmentRef]) -> Self {
        if let Some(AgentToolDisplay::Content { blocks }) = self.display.as_mut() {
            for image in images {
                let Some(index) = image.tool_output_index else {
                    continue;
                };
                match blocks.get_mut(index) {
                    Some(hanafubuki_agent_contracts::AgentOutputBlock::Image { bytes, .. }) => {
                        *bytes = image.byte_length
                    }
                    Some(hanafubuki_agent_contracts::AgentOutputBlock::Resource {
                        bytes, ..
                    }) => *bytes = Some(image.byte_length),
                    _ => {}
                }
            }
        }
        self
    }
}

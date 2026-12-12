//! The kernel's token estimates of model requests and history, on the one
//! bytes-per-token estimate (`hanafubuki_agent_contracts::estimate_tokens`).

use hanafubuki_agent_contracts::estimate_tokens;
use hanafubuki_agent_model_api::{GeminiReplayPart, ModelReasoningReplay};

use super::*;

/// The tokens `request` is estimated at: its serialized bytes without media
/// payloads, plus a per-image estimate. Compaction adds growth in this
/// estimate to the provider's last reported prompt when one is available.
pub(in crate::service) fn estimate_model_request_tokens(
    request: &ModelRequest,
) -> Result<u64, AgentError> {
    estimate_model_request_tokens_with(request, hanafubuki_agent_contracts::DEFAULT_BYTES_PER_TOKEN)
}

/// [`estimate_model_request_tokens`] counting `bytes_per_token` bytes of
/// UTF-8 per token, as the model's own ratio says.
pub(in crate::service) fn estimate_model_request_tokens_with(
    request: &ModelRequest,
    bytes_per_token: f64,
) -> Result<u64, AgentError> {
    let (request_without_media_bytes, images) = without_media(request)?;
    hanafubuki_agent_contracts::estimate_tokens_with(
        serialized_len(&request_without_media_bytes)?,
        bytes_per_token,
    )
    .checked_add(images.tokens)
    .ok_or(AgentError::UsageOverflow {
        field: "estimated model request tokens",
    })
}

/// The images a request carries, and their estimate.
#[derive(Default)]
pub(super) struct ImageEstimate {
    pub(super) count: u64,
    pub(super) tokens: u64,
}

/// `request` with its media payloads cleared, which the bytes estimate
/// leaves to the images' own, and that estimate.
pub(super) fn without_media(
    request: &ModelRequest,
) -> Result<(ModelRequest, ImageEstimate), AgentError> {
    let mut request_without_media_bytes = request.clone();
    let mut images = ImageEstimate::default();
    for item in &mut request_without_media_bytes.input {
        match item {
            ModelInputItem::UserMessage { content } => {
                for part in content {
                    let hanafubuki_agent_model_api::ModelUserContent::InputImage {
                        data,
                        detail,
                        ..
                    } = part
                    else {
                        continue;
                    };
                    add_estimated_image_tokens(
                        &mut images,
                        data.len(),
                        matches!(detail, hanafubuki_agent_model_api::ModelImageDetail::Low),
                    )?;
                    data.clear();
                }
            }
            ModelInputItem::Reasoning {
                replay: ModelReasoningReplay::GeminiGenerate { parts, .. },
            } => {
                // Ordinary text already contributes through its assistant message.
                for part in parts {
                    if let GeminiReplayPart::Text {
                        text,
                        thought: false,
                        ..
                    } = part
                    {
                        text.clear();
                    }
                }
            }
            ModelInputItem::Reasoning {
                replay:
                    ModelReasoningReplay::GeminiInteractionsThought {
                        summary: Some(summary),
                        ..
                    },
            } => {
                for block in summary.iter_mut().filter(|block| block["type"] == "image") {
                    if let Some(bytes) = block["data"]
                        .as_str()
                        .map(|s| base64::decoded_len_estimate(s.len()))
                    {
                        add_estimated_image_tokens(
                            &mut images,
                            bytes,
                            block["resolution"] == "low",
                        )?;
                        block["data"] = serde_json::Value::String(String::new());
                    }
                }
            }
            ModelInputItem::ToolOutput { output, .. }
            | ModelInputItem::CustomToolOutput { output, .. } => {
                for part in &mut output.content {
                    match part {
                        hanafubuki_agent_tool_contracts::ToolOutputContent::Image {
                            data,
                            detail,
                            ..
                        } => {
                            add_estimated_image_tokens(
                                &mut images,
                                base64::decoded_len_estimate(data.len()),
                                matches!(
                                    detail,
                                    Some(
                                        hanafubuki_agent_tool_contracts::ToolOutputImageDetail::Low
                                    )
                                ),
                            )?;
                            data.clear();
                        }
                        hanafubuki_agent_tool_contracts::ToolOutputContent::EmbeddedResource {
                            mime_type: Some(mime_type),
                            data: Some(data),
                            ..
                        } if mime_type.starts_with("image/") => {
                            add_estimated_image_tokens(
                                &mut images,
                                base64::decoded_len_estimate(data.len()),
                                false,
                            )?;
                            data.clear();
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok((request_without_media_bytes, images))
}

/// The bytes of `value` serialized, which the estimate counts.
pub(super) fn serialized_len(value: &impl serde::Serialize) -> Result<usize, AgentError> {
    serialized_bytes(value).map(|encoded| encoded.len())
}

pub(super) fn serialized_bytes(value: &impl serde::Serialize) -> Result<Vec<u8>, AgentError> {
    serde_json::to_vec(value)
        .map_err(|error| AgentError::Protocol(format!("estimate model request: {error}")))
}

fn add_estimated_image_tokens(
    images: &mut ImageEstimate,
    byte_length: usize,
    low_detail: bool,
) -> Result<(), AgentError> {
    let tiles =
        u64::try_from(byte_length.saturating_add(256 * 1024 - 1) / (256 * 1024)).map_err(|_| {
            AgentError::UsageOverflow {
                field: "image token tiles",
            }
        })?;
    let tokens = if low_detail {
        85
    } else {
        85u64.saturating_add(170u64.saturating_mul(tiles.max(1)))
    };
    images.tokens = images
        .tokens
        .checked_add(tokens)
        .ok_or(AgentError::UsageOverflow {
            field: "image input tokens",
        })?;
    images.count = images.count.saturating_add(1);
    Ok(())
}

/// The tokens `items` are estimated at, by their retained bytes. A
/// reasoning item's text is never model input, so it is no context; only
/// the reasoning sent back from every turn (`reasoning_content`) counts, by
/// the bytes it sends back.
pub(in crate::service) fn estimate_conversation_items_tokens<'a>(
    items: impl IntoIterator<Item = &'a ConversationItem>,
) -> Result<u64, AgentError> {
    let bytes = items.into_iter().try_fold(0usize, |total, item| {
        total
            .checked_add(context_bytes(item))
            .ok_or(AgentError::UsageOverflow {
                field: "estimated conversation bytes",
            })
    })?;
    Ok(estimate_tokens(bytes))
}

fn context_bytes(item: &ConversationItem) -> usize {
    match item {
        ConversationItem::Reasoning { replay, .. } => replay
            .as_ref()
            .filter(|replay| replay.outlives_its_turn())
            .map_or(0, |replay| replay.text_len()),
        // A command's styles are never sent.
        item => item.retained_bytes().saturating_sub(item.display_bytes()),
    }
}

use super::{ModelOutputItem, ModelReasoningTextKind, ModelResponseMetadata, ModelUsage};
use serde::{Deserialize, Serialize};

/// Incremental events emitted by a model transport.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModelEvent {
    ResponseStarted {
        response_id: String,
        metadata: ModelResponseMetadata,
    },
    OutputItemAdded {
        item: ModelOutputItem,
    },
    FreeformInputDelta {
        item_id: String,
        delta: String,
    },
    /// A fragment of a function tool call's JSON arguments, as the provider
    /// streams it. Measurements only; the call's `OutputItemCompleted` is
    /// the authority for its arguments.
    ToolArgumentsDelta {
        item_id: String,
        delta: String,
    },
    AssistantTextDelta {
        item_id: String,
        delta: String,
    },
    /// A fragment of an in-progress reasoning item's text: the model's
    /// summary of its reasoning or the raw reasoning text, as `kind` says.
    /// `index` is the part it belongs to (a Responses summary or content
    /// part, 0 where the protocol has none); a new part starts a new
    /// paragraph, so consumers must not join fragments across parts.
    ReasoningDelta {
        item_id: String,
        kind: ModelReasoningTextKind,
        index: u32,
        delta: String,
    },
    OutputItemCompleted {
        item: ModelOutputItem,
    },
    ResponseCompleted {
        response_id: String,
        usage: Option<ModelUsage>,
        end_turn: Option<bool>,
    },
    /// The response stopped before it finished (Responses
    /// `response.incomplete`, for example at the output token limit). The
    /// items already completed stand; an Agent turn keeps the partial output
    /// streamed so far. `reason` is the provider's bounded reason.
    ResponseIncomplete {
        response_id: String,
        usage: Option<ModelUsage>,
        reason: String,
    },
}

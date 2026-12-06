//! What is known about a model route, fact by fact, each with its source.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::{ModelReasoningEffort, ModelStructuredOutputCapability};

/// What is known about a route; every fact may be unknown. A fact that does
/// not decode is unknown, so one bad fact never loses the others.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelMetadata {
    #[serde(default, deserialize_with = "tolerant")]
    pub context_window: Option<Sourced<u64>>,
    #[serde(default, deserialize_with = "tolerant")]
    pub max_output_tokens: Option<Sourced<u64>>,
    /// The bytes of UTF-8 one token is estimated at when the text of a
    /// request is counted rather than reported, in thousandths of a byte: a
    /// model whose tokenizer packs more text per token sees fewer tokens,
    /// and counting it at four would overstate a request. Unknown counts as
    /// four.
    #[serde(default, rename = "bytesPerToken", deserialize_with = "tolerant")]
    pub bytes_per_token_millis: Option<Sourced<u64>>,
    #[serde(default, deserialize_with = "tolerant")]
    pub reasoning: Option<Sourced<ModelReasoningSupport>>,
    #[serde(default, deserialize_with = "tolerant")]
    pub image_input: Option<Sourced<bool>>,
    /// The best rung of a structured request the route still takes; only
    /// a refusal teaches it (`Learned`), and it only lowers the protocol's.
    #[serde(default, deserialize_with = "tolerant")]
    pub structured_output: Option<Sourced<ModelStructuredOutputCapability>>,
    /// The kinds of tool the route's decoder accepts, a subset of the
    /// protocol's; only the person or a refusal teaches it, and it only
    /// narrows the protocol's.
    #[serde(default, deserialize_with = "tolerant")]
    pub tool_encoding: Option<Sourced<ModelToolEncoding>>,
}

/// The tool kinds a route's decoder accepts: every kind its protocol sends,
/// or functions alone. A gateway that speaks a protocol but decodes fewer
/// tool kinds refuses the others (`tools[1].type: unknown variant 'custom'`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelToolEncoding {
    /// Whatever the protocol's capabilities send.
    #[default]
    Native,
    /// Function tools only: a freeform tool (`custom`) is sent as a JSON
    /// function, and a native namespace, tool search or hosted web search
    /// is not sent.
    Functions,
}

impl ModelMetadata {
    /// The reasoning efforts the model may be given, as the person or the
    /// Provider named them. Only a configured or reported fact names
    /// levels, and only a configured, reported or learned one says the
    /// model takes none: models.dev's catalogue and the built-in table are
    /// guesses, so what they say is unknown here.
    pub fn known_reasoning(&self) -> KnownReasoning {
        let Some(fact) = &self.reasoning else {
            return KnownReasoning::Unknown;
        };
        match (&fact.value, fact.source) {
            (
                ModelReasoningSupport::Supported { efforts, default },
                ModelMetadataSource::Configured | ModelMetadataSource::Reported,
            ) if !efforts.is_empty() => KnownReasoning::Levels {
                efforts: efforts.clone(),
                default: default.clone(),
            },
            (
                ModelReasoningSupport::Unsupported,
                ModelMetadataSource::Configured
                | ModelMetadataSource::Reported
                | ModelMetadataSource::Learned,
            ) => KnownReasoning::Unsupported {
                learned: fact.source == ModelMetadataSource::Learned,
            },
            _ => KnownReasoning::Unknown,
        }
    }

    /// Whether the model reasons: yes for any reasoning fact that says so,
    /// levels known or not (a models.dev "yes" included); no where a
    /// configured, reported or learned fact says it takes none; else not
    /// known. Which levels it takes is [`Self::known_reasoning`]'s stricter
    /// answer.
    pub fn supports_reasoning(&self) -> Option<bool> {
        let fact = self.reasoning.as_ref()?;
        match fact.value {
            ModelReasoningSupport::Supported { .. } => Some(true),
            ModelReasoningSupport::Unsupported => matches!(
                fact.source,
                ModelMetadataSource::Configured
                    | ModelMetadataSource::Reported
                    | ModelMetadataSource::Learned
            )
            .then_some(false),
        }
    }

    /// Whether the model reads images, when that is known.
    pub fn supports_image_input(&self) -> Option<bool> {
        self.image_input.as_ref().map(|fact| fact.value)
    }

    /// The bytes of UTF-8 one token is estimated at, as known, any positive
    /// ratio; four is the default and the count of a model that says
    /// nothing.
    pub fn bytes_per_token(&self) -> f64 {
        self.bytes_per_token_millis
            .as_ref()
            .filter(|fact| fact.value > 0)
            .map_or(
                hanafubuki_agent_tool_contracts::DEFAULT_BYTES_PER_TOKEN,
                |fact| fact.value as f64 / 1000.0,
            )
    }
}

/// The reasoning efforts known for a model ([`ModelMetadata::known_reasoning`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KnownReasoning {
    /// It takes these, with this default.
    Levels {
        efforts: Vec<ModelReasoningEffort>,
        default: Option<ModelReasoningEffort>,
    },
    /// It takes none; `learned`: a refusal of the Provider taught it.
    Unsupported {
        learned: bool,
    },
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModelReasoningSupport {
    /// It reasons, at these efforts (empty: levels not reported), with this
    /// default. An effort that does not parse is left out.
    Supported {
        #[serde(default, deserialize_with = "tolerant_efforts")]
        efforts: Vec<ModelReasoningEffort>,
        #[serde(default, deserialize_with = "tolerant")]
        default: Option<ModelReasoningEffort>,
    },
    /// It takes no reasoning parameter.
    Unsupported,
}

/// A fact and where it came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sourced<T> {
    pub value: T,
    pub source: ModelMetadataSource,
    /// Milliseconds since the Unix epoch.
    #[serde(default)]
    pub observed_at_ms: u64,
}

/// Where a fact came from, in precedence order: the person's configuration,
/// a Provider's refusal, its listing, models.dev's catalogue (`Catalog`,
/// shown as `models.dev`), the built-in table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelMetadataSource {
    Configured,
    Learned,
    Reported,
    Catalog,
    BuiltIn,
}

impl ModelMetadataSource {
    /// The source as every surface names it: `configured`, `learned`,
    /// `reported`, `models.dev` or `built-in`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::Learned => "learned",
            Self::Reported => "reported",
            Self::Catalog => "models.dev",
            Self::BuiltIn => "built-in",
        }
    }
}

fn tolerant<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

fn tolerant_efforts<'de, D>(deserializer: D) -> Result<Vec<ModelReasoningEffort>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|effort| ModelReasoningEffort::parse(effort.as_str()?).ok())
        .collect())
}

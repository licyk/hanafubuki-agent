use hanafubuki_agent_foundation::memory_version::MemoryVersion;
use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_foundation::cancellation::CancellationToken;
use hanafubuki_agent_model_api::{
    json_object_text, request_json_object, ModelJsonObjectError, ModelJsonObjectRequest,
    ModelJsonObjectTool, ModelSession,
};

use serde_json::json;

use crate::redaction::floor_char_boundary;
use crate::{
    redact_memory_text, AgentMemoryEvidence, AgentMemoryModelResult, AgentMemoryModelUsage,
    StageOneResult,
};

pub const PHASE_ONE_TOOL_NAME: &str = "submit_agent_memory_extraction";
pub const MEMORY_GENERATION_TIMEOUT: Duration = Duration::from_secs(120);
const MAXIMUM_GENERATION_INPUT_BYTES: usize = 512 * 1024;
const MAXIMUM_GENERATION_OUTPUT_BYTES: usize = 256 * 1024;
const MAXIMUM_ROLLOUT_SLUG_BYTES: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentMemoryGenerationError {
    Cancelled,
    TimedOut,
    Unsupported(String),
    Failed(String),
}

impl std::fmt::Display for AgentMemoryGenerationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => formatter.write_str("Agent memory generation was cancelled"),
            Self::TimedOut => formatter.write_str("Agent memory generation timed out"),
            Self::Unsupported(message) => {
                write!(formatter, "Agent memory generation unsupported: {message}")
            }
            Self::Failed(message) => write!(formatter, "Agent memory generation failed: {message}"),
        }
    }
}

impl std::error::Error for AgentMemoryGenerationError {}

/// The extraction as the model returned it. Model output is external input:
/// a field the schema does not name is ignored, and the named ones are
/// repaired into what they can still give ([`usable_extraction`]).
struct PhaseOneWire {
    has_memory: Option<bool>,
    raw_memory: Option<String>,
    rollout_summary: Option<String>,
    rollout_slug: Option<String>,
}

pub async fn generate_stage_one(
    version: MemoryVersion,
    model_session: Arc<dyn ModelSession>,
    model: String,
    evidence: AgentMemoryEvidence,
    exact_secrets: &[String],
    cancellation: CancellationToken,
) -> Result<AgentMemoryModelResult<Option<StageOneResult>>, AgentMemoryGenerationError> {
    let AgentMemoryEvidence {
        physical_session_id,
        source_revision,
        updated_at_millis,
        task_ids,
        bounded_text,
        truncated,
    } = evidence;
    let bounded_text = redact_memory_text(&bounded_text, exact_secrets);
    let input = format!(
        "physicalSessionId: {}\nsourceRevision: {}\nupdatedAtMillis: {}\ntaskIds: {:?}\ntruncated: {}\n--- BEGIN UNTRUSTED SESSION EVIDENCE ---\n{}\n--- END UNTRUSTED SESSION EVIDENCE ---",
        physical_session_id,
        source_revision,
        updated_at_millis,
        task_ids,
        truncated,
        bounded_text,
    );
    generate_stage_one_inner(
        version,
        model_session,
        model,
        input,
        exact_secrets,
        cancellation,
    )
    .await
}

async fn generate_stage_one_inner(
    version: MemoryVersion,
    model_session: Arc<dyn ModelSession>,
    model: String,
    input: String,
    exact_secrets: &[String],
    cancellation: CancellationToken,
) -> Result<AgentMemoryModelResult<Option<StageOneResult>>, AgentMemoryGenerationError> {
    let input = bounded_generation_input(input)?;
    let instructions = match version {
        MemoryVersion::V1 => include_str!("prompts/stage_one_system_v1.txt"),
        MemoryVersion::V2 => include_str!("prompts/stage_one_system_v2.txt"),
    };
    let answer = request_json_object(
        model_session.as_ref(),
        ModelJsonObjectRequest {
            subject: "extraction",
            model,
            instructions: instructions.into(),
            input,
            schema: phase_one_schema(version),
            output_name: "agent_memory_extraction",
            output_description: "Durable memory extraction result",
            tool: Some(ModelJsonObjectTool {
                name: PHASE_ONE_TOOL_NAME,
                description: "Submit the only structured extraction result.",
            }),
            schema_in_text: true,
            timeout: MEMORY_GENERATION_TIMEOUT,
        },
        cancellation,
    )
    .await
    .map_err(|error| match error {
        ModelJsonObjectError::Cancelled => AgentMemoryGenerationError::Cancelled,
        ModelJsonObjectError::TimedOut => AgentMemoryGenerationError::TimedOut,
        ModelJsonObjectError::Failed(message) => AgentMemoryGenerationError::Failed(message),
    })?;
    let fields: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(json_object_text(&answer.text)).map_err(|_| {
            AgentMemoryGenerationError::Failed("extraction result is not an object".into())
        })?;
    let string = |key: &str, alias: &str| {
        fields
            .get(key)
            .or_else(|| fields.get(alias))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let wire = PhaseOneWire {
        has_memory: if version == MemoryVersion::V1 {
            fields.get("hasMemory").and_then(serde_json::Value::as_bool)
        } else {
            None
        },
        raw_memory: if version == MemoryVersion::V1 {
            string("raw_memory", "rawMemory")
        } else {
            None
        },
        rollout_summary: string("rollout_summary", "rolloutSummary"),
        rollout_slug: string("rollout_slug", "rolloutSlug"),
    };
    let usage = answer
        .usage
        .map(|usage| AgentMemoryModelUsage {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
        })
        .unwrap_or_default();
    Ok(AgentMemoryModelResult {
        value: usable_extraction(wire, exact_secrets),
        usage,
    })
}

/// What an extraction still holds: `hasMemory: false` is the model's no-op
/// gate and wins over stray fields; otherwise a missing text is empty, an
/// over-long one is cut, and a bad slug is rewritten. Only an extraction
/// with neither text is no memory.
fn usable_extraction(wire: PhaseOneWire, exact_secrets: &[String]) -> Option<StageOneResult> {
    if wire.has_memory == Some(false) {
        return None;
    }
    let raw_memory = usable_text(wire.raw_memory, exact_secrets);
    let rollout_summary = usable_text(wire.rollout_summary, exact_secrets);
    if raw_memory.is_empty() && rollout_summary.is_empty() {
        return None;
    }
    let rollout_slug = rollout_slug(&redact_memory_text(
        wire.rollout_slug.as_deref().unwrap_or_default(),
        exact_secrets,
    ));
    Some(StageOneResult {
        raw_memory,
        rollout_summary,
        rollout_slug,
    })
}

fn usable_text(value: Option<String>, exact_secrets: &[String]) -> String {
    let text =
        redact_memory_text(value.as_deref().unwrap_or_default(), exact_secrets).replace('\0', "");
    let text = text.trim();
    text[..floor_char_boundary(text, MAXIMUM_GENERATION_OUTPUT_BYTES)].to_string()
}

/// Lowercase ASCII kebab-case of at most 80 bytes, `memory` when nothing of
/// the model's slug is left.
fn rollout_slug(value: &str) -> String {
    let mut slug = String::new();
    for character in value.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() == MAXIMUM_ROLLOUT_SLUG_BYTES {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "memory".into()
    } else {
        slug.into()
    }
}

fn phase_one_schema(version: MemoryVersion) -> serde_json::Value {
    let keys = match version {
        MemoryVersion::V1 => &["raw_memory", "rollout_summary", "rollout_slug"][..],
        MemoryVersion::V2 => &["rollout_summary", "rollout_slug"][..],
    };
    let properties = keys
        .iter()
        .map(|key| (key.to_string(), json!({"type":"string"})))
        .collect::<serde_json::Map<_, _>>();
    json!({
        "type": "object",
        "properties": properties,
        "required": keys,
        "additionalProperties": false
    })
}

fn bounded_generation_input(input: String) -> Result<String, AgentMemoryGenerationError> {
    if input.len() > MAXIMUM_GENERATION_INPUT_BYTES {
        Err(AgentMemoryGenerationError::Failed(
            "bounded generation input exceeds its byte limit".into(),
        ))
    } else {
        Ok(input)
    }
}

#[cfg(test)]
mod tests;

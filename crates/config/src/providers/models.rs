//! Per-model overrides (`providers[].models."<model id>"`): what the person
//! configures for one model of a Provider, beside the shared model policy.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::fields::Fields;

pub use hanafubuki_agent_settings_types::{
    AgentModelImageInput, AgentModelOverrideSettings, AgentModelToolEncoding,
};

const MAX_MODEL_ID_BYTES: usize = 256;

/// The overrides of the Provider at `providers[index]`, model by model and
/// field by field: a field that cannot be used is unset, a model whose
/// entry is not a table or whose id is not one is dropped, each recorded
/// as a repair.
pub(super) fn decode_models(
    fields: &mut Fields<'_>,
    index: usize,
    raw: &Value,
) -> BTreeMap<String, AgentModelOverrideSettings> {
    let path = format!("providers[{index}].models");
    let Some(entries) = raw.as_object() else {
        fields.invalid(
            &path,
            Some("the model overrides are not a table and were dropped"),
        );
        return BTreeMap::new();
    };
    let mut models = BTreeMap::new();
    for (model, entry) in entries {
        let entry_path = format!("{path}.\"{model}\"");
        let Some(object) = entry.as_object().filter(|_| is_model_id(model)) else {
            fields.invalid(
                &entry_path,
                Some("an unusable model override was dropped; the others are kept"),
            );
            continue;
        };
        let mut entry = Fields::nested(object, fields.path(&entry_path), fields.repairs());
        let overrides = AgentModelOverrideSettings {
            context_window_tokens: entry.read_checked("contextWindowTokens", None, positive),
            max_output_tokens: entry.read_checked("maxOutputTokens", None, positive),
            bytes_per_token_millis: entry.read_checked("bytesPerToken", None, positive),
            image_input: entry.read("imageInput", AgentModelImageInput::Auto),
            reasoning_efforts: entry.read("reasoningEfforts", None),
            tool_encoding: entry.read("toolEncoding", None),
        };
        models.insert(model.clone(), overrides);
    }
    models
}

fn is_model_id(model: &str) -> bool {
    !model.trim().is_empty() && model.len() <= MAX_MODEL_ID_BYTES
}

fn positive(value: Option<u64>) -> Result<Option<u64>, String> {
    match value {
        Some(0) => Err("must be positive".to_string()),
        value => Ok(value),
    }
}

use crate::{classify_remote_model_error, ModelError};

fn classify(status: Option<u16>, code: Option<&str>, message: &str) -> ModelError {
    classify_remote_model_error(
        status,
        code.map(str::to_owned),
        message.to_owned(),
        Some("req-1".into()),
    )
}

fn is_reasoning_refusal(status: Option<u16>, code: Option<&str>, message: &str) -> bool {
    matches!(
        classify(status, code, message),
        ModelError::UnsupportedReasoning { .. }
    )
}

#[test]
fn refusals_of_each_reasoning_parameter_count_at_400_and_422() {
    let refusals = [
        // OpenAI Responses, as reported in openai/openai-python#2532.
        (
            Some("invalid_request_error"),
            "Unsupported parameter: 'reasoning.effort' is not supported with this model.",
        ),
        // OpenAI Chat Completions, as reported on OpenAI's forum; the
        // `unsupported_value` wording is illustrative.
        (
            Some("unsupported_parameter"),
            "Unsupported parameter: 'reasoning_effort' is not supported with this model.",
        ),
        (
            Some("unsupported_value"),
            "Unsupported value: 'reasoning_effort' does not support 'minimal' with this model.",
        ),
        // Anthropic's documented refusals of a thinking form, then its
        // wording for an unknown field, applied to ours (illustrative).
        (
            Some("invalid_request_error"),
            "adaptive thinking is not supported on this model",
        ),
        (
            Some("invalid_request_error"),
            "\"thinking.type.enabled\" is not supported for this model. Use \"thinking.type.adaptive\" and \"output_config.effort\" to control thinking behavior.",
        ),
        (None, "output_config: Extra inputs are not permitted"),
        (None, "thinking: Extra inputs are not permitted"),
        // Illustrative wordings of compatible servers, not recorded ones.
        (None, "Unrecognized request argument supplied: reasoning_effort"),
        (None, "Unknown parameter: 'reasoning'."),
        (None, "create() got an unexpected keyword argument 'reasoning_effort'"),
        (None, "The parameter reasoning_effort is not allowed for this model"),
        (None, "this model doesn't support thinking"),
    ];
    for (code, message) in refusals {
        for status in [400, 422] {
            assert!(
                is_reasoning_refusal(Some(status), code, message),
                "{status} {code:?} {message}"
            );
        }
    }
}

#[test]
fn a_refusal_keeps_what_the_provider_said() {
    assert_eq!(
        classify(
            Some(400),
            Some("unsupported_parameter"),
            "Unsupported parameter: 'reasoning_effort'"
        ),
        ModelError::UnsupportedReasoning {
            status: Some(400),
            code: Some("unsupported_parameter".into()),
            message: "Unsupported parameter: 'reasoning_effort'".into(),
            request_id: Some("req-1".into()),
        }
    );
}

#[test]
fn a_refusal_code_counts_only_with_a_reasoning_parameter_named() {
    assert!(is_reasoning_refusal(
        Some(400),
        Some("unsupported_value"),
        "'reasoning_effort' must be one of 'low', 'medium' or 'high'"
    ));
    assert!(!is_reasoning_refusal(
        Some(400),
        Some("unsupported_parameter"),
        "Unsupported parameter: 'temperature' is not supported with this model."
    ));
}

#[test]
fn other_statuses_and_in_band_errors_never_count() {
    let message = "Unsupported parameter: 'reasoning_effort' is not supported with this model.";
    for status in [None, Some(401), Some(404), Some(413), Some(429), Some(500)] {
        assert!(
            !is_reasoning_refusal(status, Some("unsupported_parameter"), message),
            "{status:?}"
        );
    }
}

#[test]
fn unrelated_refusals_stay_remote() {
    let unrelated = [
        "Unsupported parameter: 'max_tokens' is not supported with this model.",
        // Name a reasoning parameter, but refuse something else.
        "Thinking may not be enabled when tool_choice forces tool use.",
        "`max_tokens` must be greater than `thinking.budget_tokens`.",
        "thinking.budget_tokens: Input should be greater than or equal to 1024",
        "messages.1.content.0: Invalid `signature` in `thinking` block.",
        "Expected `thinking` or `redacted_thinking`, but found `tool_use`.",
    ];
    for message in unrelated {
        assert!(
            matches!(
                classify(Some(400), Some("invalid_request_error"), message),
                ModelError::Remote { .. }
            ),
            "{message}"
        );
    }
    // A refused forced tool, not a refused reasoning parameter.
    assert!(matches!(
        classify(
            Some(400),
            Some("invalid_request_error"),
            "tool_choice: type \"tool\" and \"any\" are not supported for this model."
        ),
        ModelError::UnsupportedToolChoice { .. }
    ));
}

#[test]
fn context_overflows_and_image_refusals_stay_theirs() {
    assert!(matches!(
        classify(
            Some(400),
            Some("context_length_exceeded"),
            "This model's maximum context length is 8192 tokens, including reasoning; an unsupported amount."
        ),
        ModelError::ContextWindowExceeded { .. }
    ));
    assert!(matches!(
        classify(
            Some(400),
            None,
            "Image input is not supported by this model, with or without thinking."
        ),
        ModelError::UnsupportedImageInput { .. }
    ));
    assert!(matches!(
        classify(
            Some(429),
            Some("rate_limit_exceeded"),
            "Rate limit reached for reasoning tokens; unsupported burst."
        ),
        ModelError::Remote { .. }
    ));
}

/// DeepSeek refuses, in thinking mode with tools, an assistant message sent
/// without its `reasoning_content`; leaving the reasoning parameter out
/// would not change that. The first two wordings are illustrative of the
/// refusal its guide describes, not recorded ones; the others are servers
/// that do not take the field, also illustrative.
#[test]
fn refusals_of_reasoning_content_stay_remote() {
    let refusals = [
        "Missing `reasoning_content` field in the assistant message at message index 2. For more information, please refer to https://api-docs.deepseek.com/guides/thinking_mode",
        "The `reasoning_content` in the thinking mode must be passed back to the API.",
        "Unrecognized request argument supplied: reasoning_content",
        "reasoning_content is not supported when thinking mode is disabled",
    ];
    for message in refusals {
        for code in [None, Some("invalid_request_error")] {
            assert!(
                matches!(
                    classify(Some(400), code, message),
                    ModelError::Remote { .. }
                ),
                "{code:?} {message}"
            );
        }
    }
}

/// A gateway that decodes fewer input item kinds refuses the history's
/// `custom_tool_call` (and names `reasoning` among the kinds it does take,
/// the recorded wording): leaving the reasoning parameter out would not
/// change what it refused. The tool kinds the same decoder lacks fix it, so
/// the refusal is the encoding's, never the reasoning parameter's.
#[test]
fn a_refusal_of_a_history_item_kind_is_not_a_reasoning_refusal() {
    let recorded = "litellm.BadRequestError: OpenAIException - Failed to deserialize \
                    the JSON body into the target type: input[254]: unknown variant \
                    `custom_tool_call`, expected one of `message`, `function_call`, \
                    `function_call_output`, `reasoning`, `item_reference` at line 1 column 399710";
    for code in [None, Some("400"), Some("invalid_request_error")] {
        assert!(!is_reasoning_refusal(Some(400), code, recorded), "{code:?}");
        assert!(matches!(
            classify(Some(400), code, recorded),
            ModelError::UnsupportedToolEncoding { .. }
        ));
    }
    // The reasoning parameter itself is still refused as its own.
    assert!(is_reasoning_refusal(
        Some(400),
        Some("unsupported_parameter"),
        "Unsupported parameter: 'reasoning.effort' is not supported with this model."
    ));
}

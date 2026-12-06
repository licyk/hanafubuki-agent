use crate::{classify_remote_model_error, ModelError};

fn classify(status: Option<u16>, code: Option<&str>, message: &str) -> ModelError {
    classify_remote_model_error(
        status,
        code.map(str::to_owned),
        message.to_owned(),
        Some("req-1".into()),
    )
}

fn is_structured_output_refusal(status: Option<u16>, code: Option<&str>, message: &str) -> bool {
    matches!(
        classify(status, code, message),
        ModelError::UnsupportedStructuredOutput { .. }
    )
}

fn is_tool_choice_refusal(status: Option<u16>, code: Option<&str>, message: &str) -> bool {
    matches!(
        classify(status, code, message),
        ModelError::UnsupportedToolChoice { .. }
    )
}

fn is_tool_encoding_refusal(status: Option<u16>, code: Option<&str>, message: &str) -> bool {
    matches!(
        classify(status, code, message),
        ModelError::UnsupportedToolEncoding { .. }
    )
}

#[test]
fn refusals_of_native_structured_output_count_at_400_and_422() {
    let refusals = [
        // The reported refusal of a Responses-compatible gateway.
        (
            Some("invalid_input"),
            "Structured output (`text.format`) is not supported by this stateless gateway.",
        ),
        // Illustrative wordings of compatible servers, not recorded ones.
        (None, "Unknown parameter: 'text.format'."),
        (None, "response_format is not supported by this model"),
        (
            Some("unsupported_parameter"),
            "Unsupported parameter: 'response_format'",
        ),
        (None, "This endpoint does not support json_schema outputs"),
        (None, "structured_output: Extra inputs are not permitted"),
    ];
    for (code, message) in refusals {
        for status in [400, 422] {
            assert!(
                is_structured_output_refusal(Some(status), code, message),
                "{status} {code:?} {message}"
            );
        }
    }
}

#[test]
fn refusals_of_a_forced_tool_count_at_400_and_422() {
    let refusals = [
        // Illustrative wordings, not recorded ones.
        (
            Some("invalid_input"),
            "Forced tool calls (`tool_choice`) are not supported by this stateless gateway.",
        ),
        (None, "Unknown parameter: 'tool_choice'."),
        (None, "tools are not supported for this model"),
        (Some("unsupported_value"), "Invalid value for 'tool_choice'"),
    ];
    for (code, message) in refusals {
        for status in [400, 422] {
            assert!(
                is_tool_choice_refusal(Some(status), code, message),
                "{status} {code:?} {message}"
            );
        }
    }
}

#[test]
fn streamed_errors_must_refuse_the_named_tool_choice() {
    for message in [
        "buddy: cannot unmarshal object into Go struct field Request.tool_choice of type string",
        "Thinking mode does not support this tool_choice",
    ] {
        assert!(is_tool_choice_refusal(
            None,
            Some("upstream_error"),
            message
        ));
        assert!(!is_tool_choice_refusal(Some(503), None, message));
    }
    for message in [
        "upstream connection lost",
        "cannot unmarshal object into Go struct field Request.arguments of type string",
        "request with tool_choice exceeded rate limit",
    ] {
        assert!(matches!(
            classify(None, Some("upstream_error"), message),
            ModelError::Remote { .. }
        ));
    }
}

#[test]
fn near_misses_are_not_refusals_of_a_rung() {
    // A schema the Provider found invalid names the parameter without
    // refusing it: the rung works, the request was wrong.
    let invalid_schema = "Invalid schema for response_format 'title': In context=(), 'required' is required to be supplied";
    assert!(matches!(
        classify(Some(400), Some("invalid_request_error"), invalid_schema),
        ModelError::Remote { .. }
    ));
    assert!(matches!(
        classify(Some(400), None, "Invalid value for 'text.format.schema'."),
        ModelError::Remote { .. }
    ));
    // A server error, or an in-band native schema error, does not count.
    let reported = "Structured output (`text.format`) is not supported by this stateless gateway.";
    assert!(matches!(
        classify(Some(500), None, reported),
        ModelError::Remote { .. }
    ));
    assert!(matches!(
        classify(None, None, reported),
        ModelError::Remote { .. }
    ));
    assert!(matches!(
        classify(Some(503), None, "tool_choice is not supported"),
        ModelError::Remote { .. }
    ));
}

#[test]
fn a_structured_output_refusal_wins_over_an_image_refusal() {
    // The image classifier takes any 400 that says it only supports text.
    assert!(is_structured_output_refusal(
        Some(400),
        None,
        "This gateway only supports text output; response_format is not supported."
    ));
    assert!(matches!(
        classify(Some(400), None, "This model only supports text input."),
        ModelError::UnsupportedImageInput { .. }
    ));
}

#[test]
fn a_refusal_naming_tools_keeps_a_turns_reasoning_and_image_fallbacks() {
    assert!(matches!(
        classify(
            Some(400),
            None,
            "reasoning_effort is not supported with tools for this model"
        ),
        ModelError::UnsupportedReasoning { .. }
    ));
    assert!(matches!(
        classify(
            Some(400),
            None,
            "image input is not supported when tools are present"
        ),
        ModelError::UnsupportedImageInput { .. }
    ));
}

#[test]
fn a_gateway_that_cannot_decode_a_tool_kind_refuses_the_encoding() {
    // Recorded from a Responses-compatible gateway whose tools decoder knows
    // `function` and `namespace` only.
    let recorded = "Failed to deserialize the JSON body into the target type: \
                    tools[1].type: unknown variant `custom`, expected `function` or `namespace`";
    assert!(is_tool_encoding_refusal(Some(400), Some("400"), recorded));
    assert!(!is_tool_choice_refusal(Some(400), Some("400"), recorded));
    for message in [
        "tools[0].type: unknown variant `tool_search`",
        "Unsupported tool type: \"namespace\"",
    ] {
        assert!(
            is_tool_encoding_refusal(Some(422), None, message),
            "{message}"
        );
    }
    // A schema the gateway finds invalid is the request's, not a kind's.
    assert!(matches!(
        classify(
            Some(400),
            None,
            "tools[1].parameters: additionalProperties is not supported"
        ),
        ModelError::UnsupportedToolChoice { .. } | ModelError::Remote { .. }
    ));
    // A refusal of a forced call stays the forced call's, even when the
    // wording also names a kind.
    assert!(is_tool_choice_refusal(
        Some(400),
        None,
        "tool_choice with type \"custom\" is not allowed"
    ));
}

/// A decoder that takes no `custom` tool refuses the history replayed with
/// it too: the same encoding, named by the input item instead of the tool.
#[test]
fn a_gateway_that_cannot_decode_a_history_item_kind_refuses_the_encoding() {
    // Recorded from the gateway whose tools decoder knows `function` and
    // `namespace` only: the same request, once its history carried a
    // freeform call.
    let recorded = "litellm.BadRequestError: OpenAIException - Failed to deserialize the JSON \
                    body into the target type: input[254]: unknown variant `custom_tool_call`, \
                    expected one of `message`, `function_call`, `function_call_output`, \
                    `reasoning`, `item_reference` at line 1 column 399710";
    for code in [Some("400"), Some("invalid_request_error"), None] {
        assert!(
            is_tool_encoding_refusal(Some(400), code, recorded),
            "{code:?}"
        );
    }
    assert!(!is_tool_choice_refusal(Some(400), None, recorded));
    // Narrow: an input item the protocol always sends is the request's
    // content, not a kind the decoder lacks.
    assert!(matches!(
        classify(
            Some(400),
            None,
            "input[3]: unknown variant `input_image`, expected `input_text`"
        ),
        ModelError::Remote { .. }
    ));
    assert!(matches!(
        classify(
            Some(400),
            None,
            "input[3].content: string too long for this model"
        ),
        ModelError::Remote { .. }
    ));
}

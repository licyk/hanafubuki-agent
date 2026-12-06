//! A Provider's refusal of a structured request's rung: its native output
//! (Responses' `text.format`, Chat Completions' `response_format`) or its
//! forced tool (`tool_choice`), recognized narrowly: a broad match would
//! teach the route a lower rung on an unrelated refusal, such as a schema
//! the Provider found invalid. Matched as lowercase substrings.

/// Codes that refuse a parameter, which count only for an error that names
/// the parameter.
const CODES: [&str; 2] = ["unsupported_parameter", "unsupported_value"];

/// The names of native structured output.
const STRUCTURED_OUTPUT: [&str; 9] = [
    "text.format",
    "response_format",
    "json_schema",
    "structured output",
    "structured_output",
    "responsejsonschema",
    "response_json_schema",
    "responsemimetype",
    "response_mime_type",
];

/// Wordings that refuse a parameter.
const WORDINGS: [&str; 11] = [
    "unsupported",
    "not supported",
    "does not support",
    "doesn't support",
    "do not support",
    "unknown",
    "unrecognized",
    "unrecognised",
    "not allowed",
    "not permitted",
    "unexpected keyword",
];

/// Whether an error refuses native structured output: a status of 400 or
/// 422, and a message that names it with a refusal code or wording.
pub(crate) fn is_unsupported_structured_output(
    status: Option<u16>,
    code: Option<&str>,
    message: &str,
) -> bool {
    if !matches!(status, Some(400 | 422)) {
        return false;
    }
    let message = message.to_ascii_lowercase();
    STRUCTURED_OUTPUT.iter().any(|name| message.contains(name)) && refuses(code, &message)
}

/// Some gateways accept an SSE request before their upstream rejects the
/// named tool. The in-stream error has no HTTP error status.
pub(crate) fn is_unsupported_tool_choice(
    status: Option<u16>,
    code: Option<&str>,
    message: &str,
) -> bool {
    if !matches!(status, None | Some(400 | 422)) {
        return false;
    }
    let message = message.to_ascii_lowercase();
    if message.contains("tool_choice") {
        return refuses(code, &message)
            || (message.contains("cannot unmarshal object")
                && message.contains("tool_choice of type string"));
    }
    status.is_some()
        && ["functioncallingconfig", "function_calling_config", "tools"]
            .iter()
            .any(|name| message.contains(name))
        && refuses(code, &message)
}

/// Whether an error refuses the way the request encodes a tool: a gateway
/// whose decoder knows fewer tool kinds than the protocol sends says so as a
/// decode failure (`tools[1].type: unknown variant 'custom'`) or as an
/// unsupported tool type. A gateway that decodes no `custom` tool decodes no
/// `custom_tool_call` input either, and refuses the replayed history the same
/// way (`input[254]: unknown variant 'custom_tool_call'`); the same narrowing
/// fixes it, since one plan decides both. Narrow: the message must name a
/// tool's declared kind (`custom`, `namespace`, `tool_search`) or the input
/// item kinds only such a decoder refuses, or a known base type it expected.
/// Checked before [`is_unsupported_tool_choice`], which takes any refusal
/// naming `tools`.
pub(crate) fn is_unsupported_tool_encoding(
    status: Option<u16>,
    code: Option<&str>,
    message: &str,
) -> bool {
    if !matches!(status, None | Some(400 | 422)) {
        return false;
    }
    let message = message.to_ascii_lowercase();
    if message.contains("tool_choice") {
        return false;
    }
    let names_a_slot = ["tools[", "input[", "tool type", "tool_type", "tooltype"]
        .iter()
        .any(|slot| message.contains(slot));
    let names_a_kind = TOOL_KINDS.iter().any(|kind| message.contains(kind))
        || INPUT_ITEM_KINDS.iter().any(|kind| message.contains(kind))
        || TOOL_BASE_TYPES
            .iter()
            .any(|expected| message.contains(expected));
    names_a_kind
        && (names_a_slot
            || ["unknown variant", "unknown tool kind", "invalid tool type"]
                .iter()
                .any(|wording| message.contains(wording)))
        && (refuses(code, &message)
            || ["unknown variant", "unknown", "unsupported"]
                .iter()
                .any(|wording| message.contains(wording)))
}

/// The tool kinds beyond a plain function that a gateway may not decode.
const TOOL_KINDS: [&str; 4] = ["\"custom\"", "'custom'", "\"namespace\"", "tool_search"];

/// The input item kinds only a decoder that takes a freeform `custom` tool
/// replays: a gateway that refuses one refuses them with it.
const INPUT_ITEM_KINDS: [&str; 4] = [
    "custom_tool_call",
    "custom_tool_call_output",
    "tool_search_call",
    "tool_search_output",
];

/// The kinds such a decoder names as the ones it knows.
const TOOL_BASE_TYPES: [&str; 4] = [
    "expected `function`",
    "expected \"function\"",
    "expected 'function'",
    "\"function\" or",
];

fn refuses(code: Option<&str>, message: &str) -> bool {
    code.is_some_and(|code| CODES.iter().any(|known| code.eq_ignore_ascii_case(known)))
        || WORDINGS.iter().any(|wording| message.contains(wording))
}

#[cfg(test)]
mod tests;

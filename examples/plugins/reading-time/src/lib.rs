//! Reading pace comes from the options form. The presenter reads the same
//! structured result that the model receives.
use kardia_guest::{json, Guest, Host, Map, Meta, Request, Result, Value};

struct ReadingTime {
    words_per_minute: usize,
}

impl Guest for ReadingTime {
    type Config = Value;

    fn meta() -> Meta {
        Meta::plugin("reading-time").provide("plugin")
    }

    fn apply(host: &Host, config: Value, _: Map<String, Value>) -> Result<Self> {
        host.provide("plugin", &json!({}))?;
        let words_per_minute = match config["pace"].as_str() {
            Some("brisk") => 250,
            _ => 150,
        };
        Ok(Self { words_per_minute })
    }

    fn call(&self, _: &Host, request: Request) -> Result<Value> {
        let args = &request.args;
        let call = &args["call"];
        match request.method.as_str() {
            "tool" if args["name"] == "estimate" => {
                let text = args["arguments"]["text"].as_str().ok_or("expected text")?;
                let words = text.split_whitespace().count();
                Ok(json!({
                    "words": words,
                    "minutes": words.div_ceil(self.words_per_minute),
                    "pace": self.words_per_minute
                }))
            }
            "beforeToolUse" if call["toolName"] == "reading-time__estimate" => {
                match call["arguments"]["text"].as_str() {
                    Some(text) if !text.trim().is_empty() => Ok(Value::Null),
                    _ => Ok(json!({ "deny": "Supply a non-empty passage to estimate." })),
                }
            }
            "afterToolUse"
                if call["toolName"] == "reading-time__estimate"
                    && args["output"]["isError"] == false =>
            {
                Ok(
                    json!({ "context": ["Give the duration in minutes and the pace in words per minute."] }),
                )
            }
            // Ask for one revision when a first answer gives a bare number
            // after our label. Later answers and ordinary prose pass through.
            "continuation" if args["samplingStep"] == 1 => {
                let missing_unit = args["candidateFinalAnswer"]
                    .as_str()
                    .and_then(|answer| answer.trim().strip_prefix("Reading time:"))
                    .is_some_and(|value| value.trim().parse::<usize>().is_ok());
                if missing_unit {
                    Ok(
                        json!({ "continue": ["Include the unit after the estimated reading time."] }),
                    )
                } else {
                    Ok(Value::Null)
                }
            }
            "beforeToolUse" | "afterToolUse" | "continuation" => Ok(Value::Null),
            method => Err(format!("unknown call {method}").into()),
        }
    }
}

kardia_guest::export!(ReadingTime);

use super::RequestSample;
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize};

/// Optional observations carried only by the commit that produced them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum Measurement {
    Request(Box<RequestSample>),
}

pub(crate) fn decode_measurements<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<Measurement>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(match value {
        serde_json::Value::Array(values) => values
            .into_iter()
            .filter_map(|entry| serde_json::from_value(entry).ok())
            .collect(),
        _ => Vec::new(),
    })
}

pub(super) fn optional<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    d: D,
) -> Result<Option<T>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
}

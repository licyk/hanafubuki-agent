//! Serde's buffer for a tagged enum does not implement deserialize_u128.
//! Recover the native JSON number before decoding millisecond timestamps in event payloads.
use serde::{Deserialize, Deserializer};

pub fn required<'de, D: Deserializer<'de>>(input: D) -> Result<u128, D::Error> {
    u128::deserialize(serde_json::Value::deserialize(input)?).map_err(serde::de::Error::custom)
}

pub fn optional<'de, D: Deserializer<'de>>(input: D) -> Result<Option<u128>, D::Error> {
    Option::<u128>::deserialize(serde_json::Value::deserialize(input)?)
        .map_err(serde::de::Error::custom)
}

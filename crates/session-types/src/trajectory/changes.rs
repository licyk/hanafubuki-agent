use super::RequestSample;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolFingerprint {
    pub name: String,
    pub namespace: Vec<String>,
    pub alias: String,
    pub digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallChange {
    pub call_id: String,
    pub output: bool,
    pub before: usize,
    pub after: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestChanges {
    pub baseline: bool,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub instructions: Option<String>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub tools: Option<Vec<ToolFingerprint>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<CallChange>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestDifference {
    pub reported: Option<i64>,
    pub estimated: Option<i64>,
    pub reset: bool,
    #[serde(default)]
    pub groups: Vec<(String, i64)>,
}

impl RequestSample {
    pub fn groups(&self) -> Vec<(String, u64)> {
        let Some(c) = &self.composition else {
            return vec![];
        };
        let mut groups = vec![
            ("Instructions".into(), c.instructions_tokens),
            (
                "Tool definitions".into(),
                c.tools.iter().fold(0u64, |s, t| s.saturating_add(t.tokens)),
            ),
            ("User".into(), c.user_messages_tokens),
            ("Assistant".into(), c.assistant_messages_tokens),
            ("Reasoning".into(), c.reasoning_tokens),
            ("Tool calls and results".into(), c.tool_calls_tokens),
            ("Continuation".into(), c.continuation_tokens),
            ("Compaction".into(), c.compaction_summaries_tokens),
            ("Images".into(), c.image_tokens),
            ("Other".into(), c.other_tokens),
        ];
        groups.extend(
            c.sections
                .iter()
                .map(|g| (format!("Context · {}", g.kind), g.tokens)),
        );
        groups
    }

    pub fn difference(&self, previous: &Self) -> RequestDifference {
        let mut diff = RequestDifference::default();
        if !self.comparable(previous) {
            diff.reset = true;
            return diff;
        }
        let change = |now: u64, old: u64| i64::try_from(i128::from(now) - i128::from(old)).ok();
        diff.reported = self
            .reported
            .zip(previous.reported)
            .and_then(|(now, old)| change(now.input, old.input));
        diff.estimated = self
            .estimated_input
            .zip(previous.estimated_input)
            .and_then(|(now, old)| change(now, old));
        if self.composition.is_some() && previous.composition.is_some() {
            let mut before = previous
                .groups()
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>();
            for (name, tokens) in self.groups() {
                if let Some(delta) =
                    change(tokens, before.remove(&name).unwrap_or(0)).filter(|v| *v != 0)
                {
                    diff.groups.push((name, delta));
                }
            }
            for (name, tokens) in before {
                if let Some(delta) = change(0, tokens).filter(|v| *v != 0) {
                    diff.groups.push((name, delta));
                }
            }
            diff.groups
                .sort_by_key(|(_, delta)| std::cmp::Reverse(delta.unsigned_abs()));
        }
        diff
    }
}

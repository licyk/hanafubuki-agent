//! Collect fingerprints and byte deltas during composition. The previous
//! basis retains identifiers and counts only.
use super::*;
use crate::trajectory::{CallChange, RequestChanges, ToolFingerprint};
use crate::ToolSpec;
use sha2::{Digest, Sha256};

#[derive(Default)]
pub(in crate::service) struct RequestBasis {
    instructions: String,
    tools: Vec<ToolFingerprint>,
    calls: BTreeMap<(String, bool), Option<usize>>,
    pub(super) route: [u8; 32],
    pub(super) window: Option<crate::AgentContextWindowId>,
    pub(super) ratio: u64,
}

impl RequestBasis {
    pub(super) fn instructions(&mut self, text: &str) {
        self.instructions = digest(text.as_bytes());
    }

    pub(super) fn tool(&mut self, spec: &ToolSpec) -> Result<usize, AgentError> {
        let bytes = super::estimate::serialized_bytes(spec)?;
        let (name, namespace, alias) = if let Some(name) = spec.name() {
            (
                name.local_name().to_string(),
                name.namespace().to_vec(),
                name.flattened_alias(),
            )
        } else {
            let name = if matches!(spec, ToolSpec::ToolSearch(_)) {
                "tool_search"
            } else {
                "web_search"
            };
            (name.into(), Vec::new(), name.into())
        };
        self.tools.push(ToolFingerprint {
            name,
            namespace,
            alias,
            digest: digest(&bytes),
        });
        Ok(bytes.len())
    }

    pub(super) fn input(&mut self, item: &ModelInputItem, bytes: usize) {
        let (id, output) = match item {
            ModelInputItem::ToolCall { call_id, .. }
            | ModelInputItem::CustomToolCall { call_id, .. }
            | ModelInputItem::ToolSearchCall { call_id, .. } => (call_id, false),
            ModelInputItem::ToolOutput { call_id, .. }
            | ModelInputItem::CustomToolOutput { call_id, .. }
            | ModelInputItem::ToolSearchOutput { call_id, .. } => (call_id, true),
            _ => return,
        };
        // A repeated wire ID cannot safely attribute a delta to one call.
        self.calls
            .entry((id.clone(), output))
            .and_modify(|slot| *slot = None)
            .or_insert(Some(bytes));
    }

    pub(super) fn changes(&self, previous: Option<&Self>) -> RequestChanges {
        let previous = previous
            .filter(|p| self.route == p.route && self.window == p.window && self.ratio == p.ratio);
        let mut changes = RequestChanges {
            baseline: previous.is_none(),
            instructions: previous
                .is_none_or(|p| p.instructions != self.instructions)
                .then(|| self.instructions.clone()),
            tools: previous
                .is_none_or(|p| p.tools != self.tools)
                .then(|| self.tools.clone()),
            calls: Vec::new(),
        };
        if let Some(p) = previous {
            for (key, now) in &self.calls {
                if let (Some(after), Some(before)) =
                    (*now, p.calls.get(key).copied().unwrap_or(Some(0)))
                {
                    if before != after {
                        changes.calls.push(CallChange {
                            call_id: key.0.clone(),
                            output: key.1,
                            before,
                            after,
                        });
                    }
                }
            }
            for (key, before) in &p.calls {
                if !self.calls.contains_key(key) {
                    if let Some(before) = before {
                        changes.calls.push(CallChange {
                            call_id: key.0.clone(),
                            output: key.1,
                            before: *before,
                            after: 0,
                        });
                    }
                }
            }
            changes
                .calls
                .sort_by_key(|v| std::cmp::Reverse(v.before.abs_diff(v.after)));
        }
        changes
    }
}

fn digest(bytes: &[u8]) -> String {
    super::hex_digest(&Sha256::digest(bytes).into())
}

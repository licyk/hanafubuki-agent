use serde::{Deserialize, Serialize};

/// Selects a memory pipeline and its independent workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryVersion {
    #[default]
    V1,
    V2,
}

impl MemoryVersion {
    pub fn write_versions(self, dual_write: bool) -> &'static [Self] {
        match (self, dual_write) {
            (Self::V1, true) => &[Self::V1, Self::V2],
            (Self::V1, false) => &[Self::V1],
            (Self::V2, _) => &[Self::V2],
        }
    }
}

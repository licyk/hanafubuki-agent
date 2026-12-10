// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

use super::FileTarget;
impl FileTarget {
    pub(crate) fn link(destination: &str) -> Option<Self> {
        let (path, line) = hanafubuki_agent_foundation::file_links::document_link(destination)?;
        Some(Self::Document {
            path: path.into(),
            line,
        })
    }
}

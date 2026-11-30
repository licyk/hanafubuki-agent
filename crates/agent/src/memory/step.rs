//! What memory contributes to a sampling step, for the `memory` plugin: the
//! context the model is given, whether external content pollutes a
//! session's contribution, and the citations an answer carries.

use super::*;

impl AgentMemoryApplication {
    /// The published memory summary, read as it stands for every sampling
    /// step, while memory retrieval is enabled.
    pub(crate) fn load_prompt_context(
        &self,
        memory: &hanafubuki_agent_config::AgentMemorySettings,
        version: MemoryVersion,
    ) -> Result<Option<AgentMemoryContext>, String> {
        if !memory.enabled || !memory.use_memories {
            return Ok(None);
        }
        let repository = self.repository_for(version)?;
        let Some(mut context) = repository.load_context().map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let template = match version {
            MemoryVersion::V1 => include_str!("prompts/read_v1.txt"),
            MemoryVersion::V2 => include_str!("prompts/read_v2.txt"),
        };
        let native = hanafubuki_agent_foundation::paths::normalize_path;
        let (guide, base, notes) = if memory.dedicated_tools {
            ("Use memories.list, memories.search and memories.read with paths relative to the memory root. Use memories.add_ad_hoc_note for explicit updates.\n", ".".into(), "extensions/ad_hoc/notes".into())
        } else {
            let notes = repository
                .user_note_workspace()
                .map_err(|e| e.to_string())?
                .join("extensions/ad_hoc/notes");
            (
                "",
                native(repository.paths().artifacts.clone())?
                    .display()
                    .to_string(),
                native(notes)?.display().to_string(),
            )
        };
        let instructions = template
            .trim_end()
            .replace("{{ base_path }}/extensions/ad_hoc/notes", &notes)
            .replace("{{ base_path }}", &base)
            .replace("{{ memory_summary }}", &context.summary);
        context.summary = format!("{guide}{instructions}");
        Ok(Some(context))
    }

    pub(crate) fn excludes_external_context(&self) -> Result<bool, String> {
        let memory = self.settings()?;
        Ok(memory.enabled && memory.exclude_external_context)
    }

    pub(crate) fn process_final_answer(
        &self,
        version: MemoryVersion,
        generation: u64,
        text: &str,
    ) -> Result<AgentProcessedMemoryAnswer, String> {
        let parsed = match hanafubuki_agent_memory::parse_memory_citations(text) {
            Ok(parsed) => parsed,
            Err(error) => {
                log::warn!("Ignoring malformed Agent memory citations: {error}");
                return Ok(AgentProcessedMemoryAnswer {
                    visible_text: text.to_string(),
                    citations: Vec::new(),
                });
            }
        };
        if parsed.citations.is_empty() {
            return Ok(AgentProcessedMemoryAnswer {
                visible_text: parsed.visible_text,
                citations: Vec::new(),
            });
        }
        Ok(AgentProcessedMemoryAnswer {
            visible_text: parsed.visible_text,
            citations: parsed
                .citations
                .into_iter()
                .map(|citation| AgentMemoryCitationSnapshot {
                    version,
                    generation,
                    resource_id: citation.resource_id,
                    start_line: citation.start_line,
                    end_line: citation.end_line,
                    note: citation.note,
                    source_session_ids: citation.source_session_ids,
                })
                .collect(),
        })
    }
}

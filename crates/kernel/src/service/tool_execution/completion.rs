use super::*;

impl AgentService {
    pub(super) async fn finish_tool_call(
        &self,
        identity: TurnIdentity,
        call: &ModelToolCall,
        output: AgentToolOutput,
        compression: Option<crate::AgentCoreTool>,
        timing: Option<measurements::ToolTiming>,
        event_sink: &dyn AgentEventSink,
    ) -> Result<(), AgentError> {
        let (mut output, truncation) = crate::tool_output::canonicalize_agent_tool_output(
            output,
            self.inner.limits.maximum_tool_output_bytes,
        );
        trace_tool_result(identity, &output);
        let is_error = output.is_error();
        let skill_context = output.skill_context;
        let mut images = self.stage_tool_output_images(identity.session_id, &mut output.output)?;
        images.extend(
            output
                .prepared_images
                .into_iter()
                .map(|image| {
                    self.inner
                        .history_store
                        .stage_image_attachment(identity.session_id, image)
                        .map_err(history_store_error)
                })
                .collect::<Result<Vec<_>, _>>()?,
        );
        // A bounded output is no longer the text its display metadata
        // describes.
        let display_metadata = if truncation.is_none() {
            output.display_metadata
        } else {
            hanafubuki_agent_contracts::AgentToolDisplayMetadata {
                applied_patch: output.display_metadata.applied_patch,
                ..Default::default()
            }
        };
        let mut committed_items = vec![ConversationItem::ToolOutput {
            call_id: call.call_id.clone(),
            origin: call.origin(),
            output: output.output,
            truncation,
            images,
            tool_search_results: output.tool_search_results,
            display_metadata,
        }];
        if !output.selected_tools.is_empty() {
            committed_items.push(ConversationItem::ToolSelection {
                call_id: call.call_id.clone(),
                tools: output.selected_tools,
            });
        }
        if let Some(skill_context) = skill_context {
            if !self.skill_is_active_in_turn(identity, &skill_context.skill)? {
                committed_items.push(ConversationItem::SkillContext {
                    skill: skill_context.skill,
                    name: skill_context.name,
                    content: skill_context.content,
                });
            }
        }
        match compression {
            None => {
                self.commit_history_with(
                    identity,
                    timing,
                    |_| (std::borrow::Cow::Owned(committed_items), Default::default()),
                    event_sink,
                )
                .await?
            }
            // Applied again under the commit's lock: the output committed is
            // the one of the state it commits.
            Some(tool) => {
                let now = now_millis_u64();
                self.commit_history_with(
                    identity,
                    timing,
                    |record| {
                        let run = super::super::compression::compression_tool_output(
                            record,
                            tool,
                            &call.call_id,
                            &call.arguments,
                            now,
                        );
                        let mut items = committed_items;
                        if let Some(ConversationItem::ToolOutput {
                            output,
                            truncation,
                            images,
                            display_metadata,
                            ..
                        }) = items.first_mut()
                        {
                            // An export's output names the file the call
                            // wrote; this run writes none.
                            if run.export.is_none() {
                                (*output, *truncation) =
                                    crate::tool_output::canonicalize_tool_output(
                                        run.output,
                                        self.inner.limits.maximum_tool_output_bytes,
                                    );
                                *display_metadata = Default::default();
                            }
                            images.extend(run.images);
                        }
                        (
                            std::borrow::Cow::Owned(items),
                            super::super::compression::CompressionChange {
                                state: run.state,
                                content_store: run.content_store,
                                fold: run.fold.map(|fold| (call.call_id.clone(), fold)),
                            },
                        )
                    },
                    event_sink,
                )
                .await?;
                self.persist_content_store(identity.session_id);
            }
        }
        self.emit(
            identity,
            AgentEventKind::ToolCompleted {
                call_id: call.call_id.clone(),
                is_error,
            },
            event_sink,
        )
        .await
    }
}

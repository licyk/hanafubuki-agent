use super::golden::{agent_history_dir, copy_tree, golden_path};
use super::*;

#[tokio::test]
async fn recorded_tool_step_survives_page_breaks_and_the_terminal_update() {
    let (service, paths) = service_with("trajectory-recorded", |paths, _| {
        copy_tree(&golden_path("history"), &agent_history_dir(paths));
    });
    let id = AgentSessionId::new(1);
    let session = service.open_session(id, 1).unwrap();
    let usage = session.runtime.usage.unwrap();
    assert_eq!(usage.source, AgentUsageSource::Estimated);
    assert_eq!(usage.last_response_input_tokens, 9066);
    assert_eq!(usage.cumulative_input_tokens, 18077);
    let mut page = session.transcript;
    assert_eq!(page.items.len(), 1);
    let answer = &page.items[0];
    assert!(matches!(
        answer.content,
        ConversationItem::AssistantMessage {
            sampling_step: 2,
            ..
        }
    ));
    assert_eq!(answer.item_revision, 1);
    let mut rows = Vec::new();
    while let Some(cursor) = page.older_cursor.take() {
        page = service
            .read_transcript_page(AgentTranscriptPageRequest {
                session_id: id,
                through_revision: Some(page.through_revision),
                direction: AgentHistorySortDirection::Descending,
                cursor: Some(cursor),
                page_size: 1,
            })
            .unwrap();
        assert_eq!(page.items.len(), 1);
        rows.push(page.items.pop().unwrap().content);
    }
    let [ConversationItem::ToolOutput {
        call_id: result, ..
    }, ConversationItem::ToolCall { call_id, name, .. }, ConversationItem::UserMessage { .. }, ConversationItem::WorldStateUpdate { .. }, ConversationItem::TurnStart { .. }] =
        rows.as_slice()
    else {
        panic!("unexpected entries: {rows:?}");
    };
    assert_eq!(result, call_id);
    assert!(!name.is_empty());
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn trajectory_reads_each_legacy_response_once_even_across_checkpoint_only_pages() {
    use crate::trajectory::{HistoricalTiming, RowKind, TrajectoryPageRequest};
    let (service, paths) = service_with("trajectory-pages", |paths, _| {
        copy_tree(&golden_path("history"), &agent_history_dir(paths));
    });
    let id = AgentSessionId::new(1);
    service.open_session(id, 1).unwrap();
    let all = service
        .trajectory_page(TrajectoryPageRequest::latest(id, 100))
        .await
        .unwrap();
    assert!(!all.items_only);
    let mut query = TrajectoryPageRequest::latest(id, 1);
    let mut rows = Vec::new();
    let mut pages = 0;
    loop {
        let mut page = service.trajectory_page(query.clone()).await.unwrap();
        pages += 1;
        page.rows.extend(rows);
        rows = page.rows;
        query.history.through_revision = Some(page.through_revision);
        query.history.cursor = page.older_cursor;
        if query.history.cursor.is_none() {
            break;
        }
    }
    assert_eq!(pages, 12);
    // The old tool activity predates call IDs. It cannot identify the result.
    let result = rows.iter().find(|r| r.kind == RowKind::Result).unwrap();
    assert_eq!((result.started_ms, result.elapsed_ms), (None, None));
    let spans = rows
        .iter()
        .filter_map(|row| {
            let sample = row.request.as_ref()?;
            assert_eq!(row.historical_timing, Some(HistoricalTiming::Activity));
            assert_eq!(sample.attempt, None);
            assert_eq!(sample.first_output_ms, None);
            assert_eq!(row.started_ms, sample.started_ms);
            assert_eq!(row.elapsed_ms, sample.elapsed_ms);
            Some((sample.started_ms, sample.elapsed_ms))
        })
        .collect::<Vec<_>>();
    assert_eq!(
        spans,
        [
            (Some(1_793_881_428_182), Some(20)),
            (Some(1_793_881_428_371), Some(18))
        ]
    );
    let requests = rows
        .iter()
        .filter_map(|r| {
            r.request.as_ref().map(|s| {
                (
                    r.key.ordinal,
                    s.step,
                    s.input(),
                    s.cumulative_input,
                    s.reported,
                )
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(
        requests,
        [
            (4, 1, Some(9011), Some(9011), None),
            (10, 2, Some(9066), Some(18077), None)
        ]
    );
    assert_eq!(
        rows.iter().map(|r| r.key).collect::<Vec<_>>(),
        all.rows.iter().map(|r| r.key).collect::<Vec<_>>()
    );
    assert_eq!(
        rows.iter().filter(|r| r.kind == RowKind::Assistant).count(),
        1
    );
    let mut tail = TrajectoryPageRequest::latest(id, 100);
    tail.from_ordinal = Some(10);
    let recent = service.trajectory_page(tail.clone()).await.unwrap();
    assert_eq!(recent.rows.first().unwrap().key.ordinal, 10);
    assert!(recent.rows.iter().all(|r| r.key.ordinal >= 10));
    tail.history.cursor = recent.older_cursor;
    tail.history.through_revision = Some(recent.through_revision);
    tail.end_ordinal = recent.end_ordinal;
    let older = service.trajectory_page(tail.clone()).await.unwrap();
    assert!(older.rows.iter().all(|r| r.key.ordinal < 10));
    assert_eq!(older.rows.len() + recent.rows.len(), all.rows.len());
    tail.history.cursor = None;
    tail.from_ordinal = recent.end_ordinal;
    assert!(service.trajectory_page(tail).await.is_err());
    let answer = rows.iter().find(|r| r.kind == RowKind::Assistant).unwrap();
    assert!(answer.timing.turn_completed_at_millis.is_some());
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn measurements_can_be_paused_and_reset_without_disabling_queries() {
    use crate::trajectory::{CompactionStage, HistoricalTiming, RowKind, TrajectoryPageRequest};
    use hanafubuki_agent_config::{SettingChange, SettingWriteOp, SettingsWrite};
    use hanafubuki_agent_contracts::RegistryService;
    let server = FakeServer::start(vec![
        (assistant_events("answer"), Duration::ZERO),
        (tool_events("skills_list", "{}"), Duration::ZERO),
        (assistant_events("done"), Duration::ZERO),
        (assistant_events("summary"), Duration::ZERO),
        (assistant_events("continued"), Duration::ZERO),
    ])
    .await;
    let (service, paths) = configured_service("trajectory-setting", &server.base_url);
    service.start_plugins().await;
    let registry = service.test_plugin_registries().measurements;
    let id = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    let key = "pluginOptions.trajectory.recordMeasurements";
    let catalog = service.settings_catalog().await.unwrap();
    assert_eq!(
        catalog
            .sections
            .iter()
            .flat_map(|s| &s.values)
            .filter(|v| v.key == key)
            .count(),
        1
    );
    let query = TrajectoryPageRequest::latest(id, 100);
    for (index, op) in [
        None,
        Some(SettingWriteOp::Set(json!(false))),
        Some(SettingWriteOp::Reset),
    ]
    .into_iter()
    .enumerate()
    {
        let recording = index != 1;
        if let Some(op) = op {
            service
                .write_setting_values(SettingsWrite {
                    changes: vec![SettingChange {
                        key: key.into(),
                        op,
                    }],
                })
                .await
                .unwrap();
        }
        tokio::time::timeout(TEST_WAIT, async {
            loop {
                if service
                    .trajectory_page(query.clone())
                    .await
                    .is_ok_and(|p| p.recording == recording)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            registry.registry().snapshot().entries().len(),
            usize::from(recording)
        );
        service
            .start_turn(id, format!("Turn {index}").into())
            .await
            .unwrap();
        if !recording {
            let before = service.snapshot(id).unwrap();
            service
                .compact_session(id, before.generation, before.revision)
                .await
                .unwrap();
        }
        let page = service.trajectory_page(query.clone()).await.unwrap();
        let samples = page
            .rows
            .iter()
            .filter_map(|r| r.request.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(samples.len(), [1, 3, 4][index]);
        let latest = samples.last().unwrap();
        assert_eq!(latest.composition.is_some(), recording);
        assert_eq!(latest.attempt.is_some(), recording);
        assert!(latest.started_ms.is_some() && latest.elapsed_ms.is_some());
        assert!(samples[0].composition.is_some());
        if !recording {
            for kind in [RowKind::Tool, RowKind::Result] {
                let tool = page.rows.iter().find(|r| r.kind == kind).unwrap();
                assert!(tool.tool.is_none());
                assert_eq!(tool.historical_timing, Some(HistoricalTiming::Activity));
                assert!(tool.started_ms.is_some() && tool.elapsed_ms.is_some());
            }
            let mut spans = page
                .rows
                .iter()
                .filter(|r| r.compaction.is_some() && r.elapsed_ms.is_some());
            let generated = spans.next().unwrap();
            let info = generated.compaction.as_deref().unwrap();
            assert_eq!(info.stage, CompactionStage::Generated);
            assert_eq!(
                generated.historical_timing,
                Some(HistoricalTiming::Compaction)
            );
            assert_eq!(
                generated.started_ms.unwrap() + generated.elapsed_ms.unwrap(),
                info.at_ms
            );
            assert!(spans.next().is_none());
        }
    }
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    assert!(service
        .shutdown_plugins(Instant::now() + TEST_SHUTDOWN_DEADLINE)
        .await
        .is_empty());
    assert!(!registry.subscribed());
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn cross_page_tools_and_request_changes_use_the_original_step() {
    use crate::trajectory::{
        DetailSection, RowKind, TrajectoryDetailRequest, TrajectoryPageRequest,
    };
    let call = String::from_utf8(tool_events("skills_list","{}")).unwrap()
        .replace("\"end_turn\":false", "\"end_turn\":false,\"usage\":{\"input_tokens\":1200,\"output_tokens\":5,\"input_tokens_details\":{\"cached_tokens\":900}}");
    let server = FakeServer::start(vec![
        (call.into_bytes(), Duration::ZERO),
        (assistant_events("done"), Duration::ZERO),
    ])
    .await;
    let (service, paths) = configured_service("trajectory-details", &server.base_url);
    let id = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    service.start_turn(id, "list skills".into()).await.unwrap();
    let mut query = TrajectoryPageRequest::latest(id, 1);
    let mut steps = vec![];
    let mut tools = vec![];
    loop {
        let page = service.trajectory_page(query.clone()).await.unwrap();
        query.history.through_revision = Some(page.through_revision);
        query.end_ordinal = page.end_ordinal;
        for row in page.rows {
            let section = match row.kind {
                RowKind::Request => {
                    let sample = row.request.unwrap();
                    let changes = sample.changes.as_ref().unwrap();
                    steps.push(sample.step);
                    if sample.step == 1 {
                        let usage = sample.reported.unwrap();
                        assert_eq!((usage.input, usage.cache_read), (1200, Some(900)));
                        assert!(changes.baseline);
                        assert!(changes
                            .tools
                            .as_ref()
                            .unwrap()
                            .iter()
                            .any(|tool| tool.alias == "skills_list"));
                        continue;
                    }
                    assert!(sample.reported.is_none());
                    assert!(changes.tools.is_none());
                    assert!(!changes.baseline);
                    assert_eq!(changes.calls.len(), 2);
                    assert!(changes
                        .calls
                        .iter()
                        .all(|c| c.call_id == "call-tool" && c.after > c.before));
                    DetailSection::Changes
                }
                RowKind::Tool | RowKind::Result => {
                    assert_eq!(row.step, Some(1));
                    if row.kind == RowKind::Result {
                        assert!(row.tool.is_some());
                        assert_eq!(row.historical_timing, None);
                    }
                    tools.push(row.kind);
                    DetailSection::Overview
                }
                _ => continue,
            };
            let detail = service
                .trajectory_detail(TrajectoryDetailRequest {
                    page: query.clone(),
                    key: row.key,
                    section,
                    offset: 0,
                })
                .await
                .unwrap();
            if row.kind == RowKind::Request {
                assert!(detail.text.contains("Estimated input"));
                assert!(detail.text.contains("call-tool result"));
                assert!(!detail.text.contains("Reported input"));
            } else {
                assert!(detail.display.unwrap().display.is_some());
            }
        }
        query.history.cursor = page.older_cursor;
        if query.history.cursor.is_none() {
            break;
        }
    }
    assert_eq!(steps, [2, 1]);
    assert_eq!(tools, [RowKind::Result, RowKind::Tool]);
    assert_eq!(server.requests().len(), 2);
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_selected_rows_authorized_image_can_be_previewed() {
    use crate::trajectory::{
        DetailSection, RowKind, TrajectoryDetailRequest, TrajectoryPageRequest,
    };
    let server = FakeServer::start(vec![(assistant_events("done"), Duration::ZERO)]).await;
    let (service, paths) = configured_service("trajectory-image", &server.base_url);
    let id = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    let image = super::model_vision::staged(&service, id);
    service
        .start_turn(
            id,
            AgentTurnInput {
                images: vec![image.clone()],
                ..AgentTurnInput::from("look")
            },
        )
        .await
        .unwrap();
    let mut query = TrajectoryPageRequest::latest(id, 32);
    let page = service.trajectory_page(query.clone()).await.unwrap();
    assert!(!serde_json::to_string(&page).unwrap().contains("base64,"));
    let user = page.rows.iter().find(|r| r.kind == RowKind::User).unwrap();
    assert_eq!(user.images, [image]);
    query.history.through_revision = Some(page.through_revision);
    query.end_ordinal = page.end_ordinal;
    let mut detail = TrajectoryDetailRequest {
        page: query,
        key: user.key,
        section: DetailSection::Image(0),
        offset: 0,
    };
    let preview = service
        .trajectory_detail(detail.clone())
        .await
        .unwrap()
        .image
        .unwrap();
    assert!(preview.starts_with("data:image/"));
    detail.key = page
        .rows
        .iter()
        .find(|r| r.kind == RowKind::Assistant)
        .unwrap()
        .key;
    assert!(service.trajectory_detail(detail).await.is_err());
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}
pub(super) async fn continue_recorded(
    service: &AgentApplicationService,
    session_id: AgentSessionId,
    original: &crate::AgentTranscriptPage,
) {
    use crate::trajectory::{DetailSection, TrajectoryDetailRequest, TrajectoryPageRequest};
    let query = TrajectoryPageRequest::latest(session_id, 100);
    let before = service.trajectory_page(query.clone()).await.unwrap();
    assert!(before.older_cursor.is_none());
    let actual = before
        .rows
        .iter()
        .filter_map(|r| r.item_id.map(|id| (r.key.source, id)))
        .collect::<Vec<_>>();
    let expected = original
        .items
        .iter()
        .rev()
        .map(|i| (i.source_session_id, i.item_id))
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
    let outcome = service
        .start_turn(session_id, "Continue.".to_string().into())
        .await
        .unwrap();
    assert_eq!(outcome.final_answer, "Continued.");
    let after = service.trajectory_page(query.clone()).await.unwrap();
    let latest = after
        .rows
        .iter()
        .rev()
        .find_map(|r| r.request.as_deref())
        .unwrap();
    assert!(latest.composition.is_some() && latest.elapsed_ms.is_some());
    let mut page = query;
    page.history.through_revision = Some(before.through_revision);
    page.end_ordinal = before.end_ordinal;
    for old in before.rows.iter().filter(|row| row.item_id.is_some()) {
        let detail = service
            .trajectory_detail(TrajectoryDetailRequest {
                page: page.clone(),
                key: old.key,
                section: DetailSection::Overview,
                offset: 0,
            })
            .await
            .unwrap();
        assert_eq!(detail.key, old.key);
        assert!(after
            .rows
            .iter()
            .any(|r| r.key == old.key && r.item_id == old.item_id));
    }
}

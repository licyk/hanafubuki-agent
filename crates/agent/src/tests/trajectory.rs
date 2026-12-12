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
    use crate::trajectory::{RowKind, TrajectoryPageRequest};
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
    let answer = rows.iter().find(|r| r.kind == RowKind::Assistant).unwrap();
    assert!(answer.timing.turn_completed_at_millis.is_some());
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

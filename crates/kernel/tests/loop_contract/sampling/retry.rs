use super::*;

#[tokio::test]
async fn interruption_after_response_start_reports_why_it_was_not_retried() {
    let mut events = deterministic_assistant_events("unused");
    events.truncate(1);
    events.push(Err(ModelError::StreamInterrupted(
        "connection reset".into(),
    )));
    let model = ScriptedEventModel::new([events]);
    let service = AgentService::new(
        Arc::new(model.clone()),
        FakeTools::new([]).await.registries(),
    );
    let session = service.create_session(config()).unwrap();

    let error = service.start_turn(session.id, "hello").await.unwrap_err();
    assert_eq!(model.requests().len(), 1);
    let events = service.events_since(session.id, None).unwrap().events;
    assert!(!events
        .iter()
        .any(|event| matches!(event.kind, AgentEventKind::ModelRetryScheduled { .. })));
    let Some(AgentEventKind::TurnFailed { reason, message }) =
        events.last().map(|event| &event.kind)
    else {
        panic!("expected the turn to fail");
    };
    assert_eq!(message, &error.to_string());
    assert!(
        message.contains("before any output arrived")
            && message.contains("not retried")
            && message.contains("connection reset"),
        "{message}"
    );
    assert_eq!(
        serde_json::to_value(reason).unwrap(),
        "model_stream_interrupted_after_response_started"
    );
    assert_eq!(
        service
            .snapshot(session.id)
            .unwrap()
            .turn
            .unwrap()
            .terminal_reason,
        Some(*reason)
    );
}

#[tokio::test]
async fn streamed_rate_limit_retries_only_before_output() {
    for (events_before_refusal, should_retry) in [(0, true), (1, true), (3, false)] {
        let mut refused = deterministic_assistant_events("partial");
        refused.truncate(events_before_refusal);
        refused.push(Err(ModelError::Remote {
            status: None,
            code: Some("rate_limited".into()),
            message: "waiting for provider capacity".into(),
            request_id: None,
        }));
        let model = ScriptedEventModel::new([refused, deterministic_assistant_events("recovered")]);
        let service = AgentService::new(
            Arc::new(model.clone()),
            FakeTools::new([]).await.registries(),
        );
        let session = service.create_session(config()).unwrap();
        let result = service.start_turn(session.id, "hello".to_string()).await;
        if should_retry {
            assert_eq!(result.unwrap().final_answer, "recovered");
            let requests = model.requests();
            assert_eq!(requests[0], requests[1]);
        } else {
            assert!(result.unwrap_err().to_string().contains("rate_limited"));
            assert_eq!(model.requests().len(), 1);
        }
    }
}

#[tokio::test]
async fn response_stream_retry_reuses_turn_session_without_duplicate_history() {
    let expected = request(vec![ModelInputItem::user_text("hello")]);
    let inner = FakeModelTransport::new([FakeModelExchange::new(
        expected,
        deterministic_assistant_events("recovered"),
    )]);
    let model = Arc::new(EstablishmentFailingModel::new(inner, true));
    use hanafubuki_agent_kernel::test_support::{measurements, with_measurements};
    use hanafubuki_agent_kernel::trajectory::{Measurement, RequestFailure, RowStatus};
    let service = AgentService::new(
        model.clone(),
        with_measurements(FakeTools::new([]).await.registries()),
    );
    let mut session_config = config();
    session_config.sampling_retry_policy = hanafubuki_agent_kernel::AgentSamplingRetryPolicy {
        maximum_retries: 2,
        initial_backoff_millis: 7,
        maximum_backoff_millis: 7,
    };
    let session = service.create_session(session_config).unwrap();

    let outcome = service
        .start_turn(session.id, "hello".to_string())
        .await
        .unwrap();

    assert_eq!(outcome.final_answer, "recovered");
    assert_eq!(model.attempts.load(Ordering::SeqCst), 2);
    assert_eq!(
        test_session_view(&service, session.id)
            .unwrap()
            .model_context
            .iter()
            .filter(|item| matches!(item, ConversationItem::UserMessage { .. }))
            .count(),
        1
    );
    let retry = service
        .events_since(session.id, None)
        .unwrap()
        .events
        .iter()
        .find_map(|event| match &event.kind {
            AgentEventKind::ModelRetryScheduled {
                current_retry,
                maximum_retries,
                delay_millis,
                ..
            } => Some((*current_retry, *maximum_retries, *delay_millis)),
            _ => None,
        });
    assert_eq!(retry, Some((1, 2, 7)));
    let observations = measurements(&service, session.id);
    let [Measurement::Request(first), Measurement::Request(second)] = observations.as_slice()
    else {
        panic!("{observations:?}")
    };
    assert_eq!(first.status, Some(RowStatus::Failed));
    assert_eq!(first.failure, Some(RequestFailure::Stream));
    assert!(first.reported.is_none());
    assert_eq!(second.status, Some(RowStatus::Completed));
    assert_eq!(second.attempt, Some(2));
    let retry = second.retry.unwrap();
    assert_eq!(retry.step, first.step);
    assert_eq!(Some(retry.attempt), first.attempt);
    assert_eq!(retry.reason, RequestFailure::Stream);
    assert_eq!(
        retry.step_offset_ms,
        Some(first.elapsed_ms.unwrap() + retry.wait_ms)
    );
}

#[tokio::test]
async fn exhausted_request_retries_are_not_replayed_by_the_agent() {
    let expected = request(vec![
        ModelInputItem::user_text("hello"),
        ModelInputItem::user_text("again"),
    ]);
    let inner = FakeModelTransport::new([FakeModelExchange::new(
        expected,
        deterministic_assistant_events("recovered next turn"),
    )]);
    let model = Arc::new(EstablishmentFailingModel::new(inner, false));
    let service = AgentService::new(model.clone(), FakeTools::new([]).await.registries());
    let session = service.create_session(config()).unwrap();

    assert!(matches!(
        service.start_turn(session.id, "hello".to_string()).await,
        Err(AgentError::ModelRequestRetriesExhausted { attempts: 3, .. })
    ));
    assert_eq!(model.attempts.load(Ordering::SeqCst), 1);
    assert_eq!(model.inner.remaining_exchanges(), 1);
    let turn = service.snapshot(session.id).unwrap().turn.unwrap();
    assert_eq!(turn.phase, AgentTurnPhase::Failed);
    assert_eq!(
        turn.terminal_reason,
        Some(AgentTurnTerminalReason::ModelRequestRetriesExhausted)
    );
    let next = service
        .start_turn(session.id, "again".to_string())
        .await
        .unwrap();
    assert_eq!(next.final_answer, "recovered next turn");
    assert_eq!(model.inner.remaining_exchanges(), 0);
}

#[tokio::test]
async fn response_stream_retry_exhaustion_fails_once_with_a_structured_reason() {
    let expected = request(vec![ModelInputItem::user_text("hello")]);
    let inner = FakeModelTransport::new([FakeModelExchange::new(
        expected,
        deterministic_assistant_events("must not run"),
    )]);
    let model = Arc::new(EstablishmentFailingModel::with_failures(inner, true, 3));
    let service = AgentService::new(model.clone(), FakeTools::new([]).await.registries());
    let session = service.create_session(config()).unwrap();

    assert!(matches!(
        service.start_turn(session.id, "hello".to_string()).await,
        Err(AgentError::ModelStreamRetriesExhausted { retries: 2, .. })
    ));
    assert_eq!(model.attempts.load(Ordering::SeqCst), 3);
    assert_eq!(model.inner.remaining_exchanges(), 1);
    let snapshot = service.snapshot(session.id).unwrap();
    let turn = snapshot.turn.unwrap();
    assert_eq!(turn.phase, AgentTurnPhase::Failed);
    assert!(turn
        .last_error
        .unwrap()
        .contains("Automatic retries exhausted (2 used)"));
    assert_eq!(
        turn.terminal_reason,
        Some(AgentTurnTerminalReason::ModelStreamRetriesExhausted)
    );
    assert_eq!(
        service
            .events_since(session.id, None)
            .unwrap()
            .events
            .iter()
            .filter(|event| matches!(event.kind, AgentEventKind::ModelRetryScheduled { .. }))
            .count(),
        2
    );
}

#[tokio::test]
async fn interruption_before_response_start_reports_disabled_stream_retries() {
    let model = ScriptedEventModel::new([vec![Err(ModelError::StreamInterrupted(
        "connection reset".into(),
    ))]]);
    let service = AgentService::new(
        Arc::new(model.clone()),
        FakeTools::new([]).await.registries(),
    );
    let mut config = config();
    config.sampling_retry_policy.maximum_retries = 0;
    let session = service.create_session(config).unwrap();
    let error = service.start_turn(session.id, "hello").await.unwrap_err();
    assert!(matches!(
        error,
        AgentError::ModelStreamRetriesExhausted { retries: 0, .. }
    ));
    assert!(error
        .to_string()
        .contains("Automatic stream retries are disabled"));
    assert_eq!(model.requests().len(), 1);
}

#[tokio::test]
async fn cancellation_interrupts_response_stream_retry_backoff() {
    let expected = request(vec![ModelInputItem::user_text("hello")]);
    let inner = FakeModelTransport::new([FakeModelExchange::new(
        expected,
        deterministic_assistant_events("must not run"),
    )]);
    let model = Arc::new(EstablishmentFailingModel::new(inner, true));
    let service = AgentService::new(model.clone(), FakeTools::new([]).await.registries());
    let session = service.create_session(config()).unwrap();
    let sink = Arc::new(SnapshotCheckingEventSink {
        service: service.clone(),
        session_id: session.id,
        events: Mutex::new(Vec::new()),
    });
    let accepted = service
        .submit_turn_with_sink(session.id, "hello".to_string(), sink)
        .unwrap();
    for _ in 0..100 {
        if service
            .events_since(session.id, None)
            .unwrap()
            .events
            .iter()
            .any(|event| matches!(event.kind, AgentEventKind::ModelRetryScheduled { .. }))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    let outcome = service
        .cancel_turn_confirmed(session.id, accepted.turn_id, accepted.generation)
        .await
        .unwrap();
    assert_eq!(outcome.phase, AgentTurnPhase::Cancelled);
    assert_eq!(outcome.reason, AgentTurnTerminalReason::UserInterrupted);
    assert_eq!(model.attempts.load(Ordering::SeqCst), 1);
    assert_eq!(model.inner.remaining_exchanges(), 1);
}

#[tokio::test]
async fn a_response_stream_interrupted_as_the_turn_is_cancelled_is_the_cancellation() {
    let model = Arc::new(CancellingInterruptedModel {
        attempts: AtomicUsize::new(0),
    });
    let service = AgentService::new(model.clone(), FakeTools::new([]).await.registries());
    let session = service.create_session(config()).unwrap();

    let result = service.start_turn(session.id, "hello".to_string()).await;

    assert!(matches!(result, Err(AgentError::Cancelled)), "{result:?}");
    assert_eq!(model.attempts.load(Ordering::SeqCst), 1);
    let turn = service.snapshot(session.id).unwrap().turn.unwrap();
    assert_eq!(turn.phase, AgentTurnPhase::Cancelled);
    assert_eq!(
        turn.terminal_reason,
        Some(AgentTurnTerminalReason::UserInterrupted)
    );
    let events = service.events_since(session.id, None).unwrap().events;
    assert!(!events.iter().any(|event| matches!(
        event.kind,
        AgentEventKind::ModelRetryScheduled { .. } | AgentEventKind::TurnFailed { .. }
    )));
    assert!(events
        .iter()
        .any(|event| matches!(event.kind, AgentEventKind::TurnCancelled { .. })));
}

#[tokio::test]
async fn per_turn_sink_observes_committed_events_in_sequence_outside_the_registry_lock() {
    let expected = request(vec![ModelInputItem::user_text("hello")]);
    let model = FakeModelTransport::new([FakeModelExchange::new(
        expected,
        deterministic_assistant_events("hello back"),
    )]);
    let service = AgentService::new(Arc::new(model), FakeTools::new([]).await.registries());
    let session = service.create_session(config()).unwrap();
    let sink = Arc::new(SnapshotCheckingEventSink {
        service: service.clone(),
        session_id: session.id,
        events: Mutex::new(Vec::new()),
    });

    service
        .start_turn_with_sink(session.id, "hello".to_string(), sink.clone())
        .await
        .unwrap();

    let events = sink.events.lock().unwrap();
    assert!(matches!(
        events.first().unwrap().kind,
        AgentEventKind::TurnStarted { role: None }
    ));
    assert!(matches!(
        events.last().unwrap().kind,
        AgentEventKind::TurnCompleted { .. }
    ));
    assert!(events
        .windows(2)
        .all(|pair| pair[0].sequence.value() + 1 == pair[1].sequence.value()));
}

#[tokio::test]
async fn cancellation_wins_before_image_fallback_retry() {
    let model = Arc::new(CancellingImageRejectionModel {
        attempts: AtomicUsize::new(0),
    });
    let service = AgentService::new(model.clone(), FakeTools::new([]).await.registries());
    let session = service.create_session(config()).unwrap();
    let input = direct_image_turn(&service, session.id, "inspect");

    assert!(matches!(
        service.start_turn(session.id, input).await,
        Err(AgentError::Cancelled)
    ));
    assert_eq!(model.attempts.load(Ordering::SeqCst), 1);
}

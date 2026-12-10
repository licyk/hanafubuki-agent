use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn activating_a_restored_provider_keeps_the_reported_context_baseline() {
    let server = FakeServer::start(vec![
        (
            with_input_tokens(assistant_events("Recorded."), 525_000),
            Duration::ZERO,
        ),
        (
            with_input_tokens(assistant_events("Continued."), 525_100),
            Duration::ZERO,
        ),
    ])
    .await;
    let (service, paths, config) = service_with_config("context-usage-restart", |_, config| {
        configure_test_provider(config, &server.base_url, None);
        config
            .mutate_providers(1, |registry| {
                registry.model_policy.context_window_tokens = Some(1_000_000);
                Ok(())
            })
            .unwrap();
    });
    let session = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();
    Box::pin(service.start_turn(session.id, " configuration".repeat(400_000).into()))
        .await
        .unwrap();
    let before = service.core.snapshot(session.id).unwrap().usage.unwrap();
    assert!(before.context_estimated_tokens.unwrap() > 1_000_000);
    shutdown_service(service).await;

    let service = reopen_service(config, test_host(&paths), &paths);
    service.core.activate_session(session.id).unwrap();
    assert_eq!(
        service.core.snapshot(session.id).unwrap().usage.unwrap(),
        before
    );
    assert_eq!(
        Box::pin(service.start_turn(session.id, "Continue.".into()))
            .await
            .unwrap()
            .final_answer,
        "Continued."
    );
    assert!(service
        .core
        .snapshot(session.id)
        .unwrap()
        .compaction
        .is_none());
    assert_eq!(server.requests().len(), 2);
    shutdown_service(service).await;
    std::fs::remove_dir_all(paths.app_data_dir).unwrap();
}

/// Mirrors the two providers and the historical fork in sessions 107 and 118.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switched_fork_counts_its_input_before_replacing_history() {
    use hanafubuki_agent_kernel::AgentSessionForkRequest;

    let old = FakeServer::start(vec![
        (
            with_input_tokens(assistant_events("Measured."), 667_997),
            Duration::ZERO,
        ),
        (
            with_input_tokens(assistant_events("Later."), 710_000),
            Duration::ZERO,
        ),
    ])
    .await;
    let new = FakeServer::start(vec![
        (br#"{"input_tokens":668010}"#.to_vec(), Duration::ZERO),
        (
            with_input_tokens(assistant_events("Continued."), 668_010),
            Duration::ZERO,
        ),
    ])
    .await;
    let (service, paths, config) = service_with_config("switched-fork-calibration", |_, config| {
        configure_test_provider(config, &old.base_url, None);
        config
            .mutate_providers(1, |registry| {
                registry.model_policy.context_window_tokens = Some(1_000_000);
                Ok(())
            })
            .unwrap();
        crate::test_support::add_test_provider(config, "provider-2", "New route", &new.base_url);
    });
    let id = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    Box::pin(service.start_turn(id, "x".repeat(884_619 * 4).into()))
        .await
        .unwrap();
    let measured = service.snapshot(id).unwrap().usage.unwrap();
    assert!(measured.context_estimated_tokens.unwrap() >= 884_619);
    let later = Box::pin(service.start_turn(id, "Later turn.".into()))
        .await
        .unwrap();
    let fork_before = |source: &AgentSessionRuntimeSnapshot| AgentSessionForkRequest {
        source_session_id: source.id,
        source_generation: source.generation,
        source_revision: source.revision,
        before_turn_id: later.turn_id,
    };
    let source = service.snapshot(id).unwrap();
    let same = service
        .fork_session_before_turn(fork_before(&source))
        .unwrap();
    assert_eq!(
        same.session.usage,
        Some(measured),
        "the opening's baseline, not the parent's latest response"
    );
    let selected = service
        .set_session_model(AgentSessionModelSelectionRequest {
            session_id: id,
            generation: source.generation,
            revision: source.revision,
            provider_id: "provider-2".into(),
            model: source.model.clone(),
        })
        .await
        .unwrap();
    let fork = service
        .fork_session_before_turn(fork_before(&selected))
        .unwrap()
        .session;
    assert_eq!(fork.usage.unwrap().context_consumed_tokens, None);
    shutdown_service(service).await;
    let service = reopen_service(config, test_host(&paths), &paths);
    let outcome = Box::pin(service.start_turn(fork.id, "Continue.".into()))
        .await
        .unwrap();
    assert_eq!(outcome.final_answer, "Continued.");
    assert!(service.snapshot(fork.id).unwrap().compaction.is_none());
    let requests = new.requests();
    assert_eq!(
        requests.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
        ["/v1/responses/input_tokens", "/v1/responses"]
    );
    let count: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    let sample: serde_json::Value = serde_json::from_slice(&requests[1].body).unwrap();
    for key in ["model", "instructions", "input", "tools", "tool_choice"] {
        assert_eq!(count[key], sample[key]);
    }
    shutdown_service(service).await;
    std::fs::remove_dir_all(paths.app_data_dir).unwrap();
}

#[derive(Clone, Copy, Debug)]
enum SwitchResponse {
    CountBelowBackgroundThreshold,
    CountOverThreshold,
    RejectOrdinaryRequest,
    AnswerWithoutUsage,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switching_routes_compacts_on_a_confirmed_count_refusal_or_later_estimate() {
    use SwitchResponse::*;
    for scenario in [
        CountBelowBackgroundThreshold,
        CountOverThreshold,
        RejectOrdinaryRequest,
        AnswerWithoutUsage,
    ] {
        let old = FakeServer::start(vec![(
            with_input_tokens(assistant_events("Recorded."), 20_000),
            Duration::ZERO,
        )])
        .await;
        let unavailable =
            crate::test_support::http_error(404, r#"{"error":{"message":"unknown endpoint"}}"#);
        let mut responses = match scenario {
            CountBelowBackgroundThreshold => vec![br#"{"input_tokens":50000}"#.to_vec()],
            CountOverThreshold => vec![br#"{"input_tokens":125000}"#.to_vec()],
            RejectOrdinaryRequest => vec![
                unavailable,
                crate::test_support::http_error(
                    400,
                    r#"{"error":{"code":"context_length_exceeded","message":"maximum context length is 150000 tokens"}}"#,
                ),
            ],
            AnswerWithoutUsage => vec![unavailable, assistant_events("First ordinary answer.")],
        };
        if !matches!(scenario, CountBelowBackgroundThreshold) {
            responses.push(assistant_events("Summary."));
        }
        responses.push(with_input_tokens(assistant_events("Done."), 12_000));
        let new = FakeServer::start(
            responses
                .into_iter()
                .map(|body| (body, Duration::ZERO))
                .collect(),
        )
        .await;
        let (service, paths) = service_with("route-switch-pressure", |_, config| {
            configure_test_provider(config, &old.base_url, None);
            crate::test_support::add_test_provider(
                config,
                "provider-2",
                "New route",
                &new.base_url,
            );
            if matches!(scenario, CountBelowBackgroundThreshold) {
                config
                    .write_settings(AgentSettingsPatch {
                        compaction: Some(crate::AgentCompactionSettings {
                            strategy: crate::AgentCompactionStrategy::Background,
                            ..Default::default()
                        }),
                        ..Default::default()
                    })
                    .unwrap();
            }
            let revision = config.providers().unwrap().revision;
            config
                .mutate_providers(revision, |registry| {
                    registry.model_policy.context_window_tokens = Some(1_000_000);
                    registry.providers[1]
                        .models
                        .entry("fixture-model".to_owned())
                        .or_default()
                        .context_window_tokens = Some(150_000);
                    Ok(())
                })
                .unwrap();
        });
        let id = service
            .create_session(AgentSessionMode::Default, None)
            .await
            .unwrap()
            .id;
        let history_bytes = if matches!(scenario, CountBelowBackgroundThreshold) {
            418_000
        } else {
            660_000
        };
        Box::pin(service.start_turn(id, "x".repeat(history_bytes).into()))
            .await
            .unwrap();
        let source = service.snapshot(id).unwrap();
        let selected = service
            .set_session_model(AgentSessionModelSelectionRequest {
                session_id: id,
                generation: source.generation,
                revision: source.revision,
                provider_id: "provider-2".into(),
                model: source.model,
            })
            .await
            .unwrap();
        assert_eq!(selected.usage.unwrap().context_window_tokens, Some(150_000));
        let mut result = Box::pin(service.start_turn(id, "Continue.".into()))
            .await
            .unwrap();
        if matches!(scenario, AnswerWithoutUsage) {
            assert_eq!(result.final_answer, "First ordinary answer.");
            let snapshot = service.snapshot(id).unwrap();
            assert!(snapshot.compaction.is_none());
            assert_eq!(
                snapshot.usage.unwrap().source,
                hanafubuki_agent_kernel::AgentUsageSource::Estimated
            );
            result = Box::pin(service.start_turn(id, "Continue again.".into()))
                .await
                .unwrap();
        }
        assert_eq!(result.final_answer, "Done.", "{scenario:?}");
        assert_eq!(
            service.snapshot(id).unwrap().compaction.is_some(),
            !matches!(scenario, CountBelowBackgroundThreshold)
        );
        let requests = new.requests();
        assert_eq!(requests[0].path, "/v1/responses/input_tokens");
        let choices: Vec<String> = requests[1..]
            .iter()
            .map(|request| {
                assert_eq!(request.path, "/v1/responses");
                let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
                body["tool_choice"].as_str().unwrap().to_owned()
            })
            .collect();
        match scenario {
            CountBelowBackgroundThreshold => assert_eq!(choices, ["auto"]),
            CountOverThreshold => assert_eq!(choices, ["none", "auto"]),
            RejectOrdinaryRequest | AnswerWithoutUsage => {
                assert_eq!(choices, ["auto", "none", "auto"])
            }
        }
        shutdown_service(service).await;
        std::fs::remove_dir_all(paths.app_data_dir).unwrap();
    }
}

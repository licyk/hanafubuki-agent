//! A session whose process is gone: opening it loads it from the disk and
//! gives it a transport. The transport is the session's own Provider's
//! while that one is configured and enabled, the default one's when it is
//! not, and none at all when there is neither — at which point the session
//! still opens and reads, and says a model must be chosen.

use hanafubuki_agent_kernel::AgentSessionId;

use super::tools::service_with_config;
use crate::test_support::*;
use crate::*;

/// A session of `service` on the Provider `provider_id`, running `model`.
async fn session_on(
    service: &AgentApplicationService,
    provider_id: &str,
    model: &str,
) -> AgentSessionId {
    let creating = service.clone();
    let created = creating
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();
    let selecting = service.clone();
    let request = AgentSessionModelSelectionRequest {
        session_id: created.id,
        generation: created.generation,
        revision: created.revision,
        provider_id: provider_id.to_string(),
        model: model.to_string(),
    };
    selecting.set_session_model(request).await.unwrap().id
}

/// Removes every Provider but `keep`, which becomes the default; `None`
/// leaves the configuration with no Provider at all.
fn keep_only(config: &AgentConfig, keep: Option<&str>) {
    let revision = config.providers().unwrap().revision;
    config
        .mutate_providers(revision, |registry| {
            match keep {
                Some(id) => {
                    registry.providers.retain(|provider| provider.id == id);
                }
                None => registry.providers.clear(),
            }
            registry.default_provider_id = keep.map(str::to_string);
            Ok(())
        })
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_whose_provider_is_gone_is_served_by_the_default_one() {
    let server = FakeServer::start(vec![(
        assistant_events("Recovered."),
        std::time::Duration::ZERO,
    )])
    .await;
    let (service, paths, config) = service_with_config("recovery-fallback", |_, config| {
        configure_test_provider(config, &server.base_url, None);
        add_test_provider(config, "provider-2", "Other", &server.base_url);
    });
    let session = session_on(&service, "provider-2", "fixture-model").await;
    // The session's own Provider is removed; the test Provider stays, as
    // the default. This is the configuration the restarted Agent reads.
    keep_only(&config, Some("provider-1"));
    // Stopping the first Agent releases the sessions' writer locks.
    shutdown_service(service).await;

    let restarted = reopen_service(config.clone(), test_host(&paths), &paths);
    // Opening it is what gives it a transport, so it is usable at once.
    assert!(restarted.activate_recovered_session(session).unwrap());
    let opened = restarted.open_session(session, 50).unwrap();
    // The record still names the Provider the session was created with: the
    // fallback serves the next turn, it does not rewrite the session.
    assert_eq!(opened.runtime.provider_id, "provider-2");
    assert_eq!(opened.runtime.model, "fixture-model");

    // And the turn it runs is served by the default Provider, which is the
    // whole point of the fallback: the session continues to work.
    let turning = restarted.clone();
    let outcome = turning
        .start_turn(session, "Continue where we stopped.".into())
        .await
        .unwrap();
    assert_eq!(outcome.final_answer, "Recovered.");
    assert_eq!(
        restarted.snapshot(session).unwrap().provider_id,
        "provider-2",
        "the recovery serves the turn; it does not rewrite the session"
    );
    shutdown_service(restarted).await;
    let _ = std::fs::remove_dir_all(&paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_with_no_provider_to_serve_it_still_opens_and_says_so() {
    let (service, paths, config) = service_with_config("recovery-no-provider", |_, config| {
        configure_test_provider(config, "http://127.0.0.1:1/v1", None);
    });
    let session = session_on(&service, "provider-1", "fixture-model").await;
    keep_only(&config, None);
    // Stopping the first Agent releases the sessions' writer locks.
    shutdown_service(service).await;

    let restarted = reopen_service(config.clone(), test_host(&paths), &paths);
    // Readable — the history is on disk — and reported as having no model,
    // which is the state the interface asks a person to choose one in.
    assert!(!restarted.activate_recovered_session(session).unwrap());
    let opened = restarted.open_session(session, 50).unwrap();
    assert_eq!(opened.runtime.model, "fixture-model");
    shutdown_service(restarted).await;
    let _ = std::fs::remove_dir_all(&paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_inherited_checkpoint_after_parent_advances() {
    let server = FakeServer::start(vec![
        (assistant_events("Done."), std::time::Duration::ZERO);
        5
    ])
    .await;
    let (service, paths, config) = service_with_config("resume-checkpoint", |_, config| {
        configure_test_provider(config, &server.base_url, None);
    });
    let root = session_on(&service, "provider-1", "fixture-model").await;
    service.start_turn(root, "First".into()).await.unwrap();
    let before = service.snapshot(root).unwrap();
    service
        .compact_session(root, before.generation, before.revision)
        .await
        .unwrap();
    let child = service
        .create_side_conversation(root, AgentSessionPersistence::Durable)
        .unwrap();
    let grandchild = service
        .fork_session_at_head(AgentSessionHeadForkRequest {
            source_session_id: child.id,
            source_revision: child.revision,
            source_generation: child.generation,
        })
        .unwrap()
        .session;
    let before = service.snapshot(root).unwrap();
    service
        .compact_session(root, before.generation, before.revision)
        .await
        .unwrap();
    let before = service.snapshot(root).unwrap();
    service
        .archive_session(root, before.generation, before.revision)
        .unwrap();
    shutdown_service(service).await;
    let restarted = reopen_service(config.clone(), test_host(&paths), &paths);
    for id in [child.id, grandchild.id] {
        assert!(restarted.resume_session(id).unwrap());
        assert_eq!(
            restarted.snapshot(id).unwrap().context_window,
            child.context_window
        );
    }
    let before = restarted.snapshot(child.id).unwrap();
    restarted
        .restore_session(child.id, before.generation, before.revision)
        .unwrap();
    let before = restarted.snapshot(child.id).unwrap();
    restarted
        .compact_session(child.id, before.generation, before.revision)
        .await
        .unwrap();
    let new_window = restarted.snapshot(child.id).unwrap().context_window;
    shutdown_service(restarted).await;
    let restarted = reopen_service(config, test_host(&paths), &paths);
    assert!(restarted.resume_session(child.id).unwrap());
    assert_eq!(
        restarted.snapshot(child.id).unwrap().context_window,
        new_window
    );
    shutdown_service(restarted).await;
    let _ = std::fs::remove_dir_all(&paths.app_data_dir);
}

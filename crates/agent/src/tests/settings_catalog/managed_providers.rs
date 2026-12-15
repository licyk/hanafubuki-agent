use super::*;
use hanafubuki_agent_config::AgentModelOverrideSettings;

fn gateway(owner: &str, address: &str) -> AgentManagedProvider {
    AgentManagedProvider {
        source: AgentContributionSource {
            owner: owner.into(),
            id: "gateway".into(),
        },
        display_name: "Fixture Provider".into(),
        protocol: AgentModelProtocol::Responses,
        base_url: address.into(),
    }
}

#[tokio::test]
async fn only_the_bound_service_can_receive_the_owners_credential() {
    let server = FakeServer::with_listings(
        Vec::new(),
        vec![FakeListing::ok(r#"{"data":[{"id":"managed-model"}]}"#)],
    )
    .await;
    let (service, paths, config) = service_with_config("managed-model", |_, config| {
        configure_test_provider(config, "http://127.0.0.1:9", None);
    });
    let connection = gateway("org.example.a", &server.base_url);
    let live = service
        .bind_managed_provider(connection.clone())
        .await
        .unwrap();
    let id = live.provider_id.clone();
    let snapshot = config.providers().unwrap();
    assert_eq!(snapshot.default_provider_id.as_deref(), Some("provider-1"));
    assert_eq!(snapshot.providers.len(), 2);
    assert!(service
        .bind_managed_provider(connection.clone())
        .await
        .is_err());
    assert!(service
        .remove_managed_provider(connection.source.clone())
        .await
        .is_err());
    assert!(service
        .run_settings_action(action(
            "providers",
            Some(&id),
            "save",
            Some(snapshot.revision),
            json!({"baseUrl":"http://127.0.0.1:7/v1"})
        ))
        .await
        .is_err());
    service
        .run_settings_action(action(
            "providers",
            Some(&id),
            "save",
            Some(snapshot.revision),
            json!({"apiToken":"managed-secret"}),
        ))
        .await
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    let row = collection(&catalog, "providers")
        .records
        .iter()
        .find(|p| p.id == id)
        .unwrap();
    assert_eq!(
        row.values["apiToken"],
        SettingValue::Text("managed-secret".into())
    );
    assert_eq!(row.secrets_set, ["apiToken"]);
    let state = service
        .managed_provider_status(&connection.source)
        .await
        .unwrap()
        .unwrap();
    assert!(state.enabled && state.active && state.has_api_token);
    assert!(!format!("{state:?}").contains("managed-secret"));
    let request = AgentProviderModelCatalogRequest {
        provider_ids: Some(vec![id.clone()]),
    };
    let models = service.list_provider_models(request.clone()).await.unwrap();
    assert_eq!(models[0].models[0].entry.id, "managed-model");
    assert_eq!(
        server.listing_requests()[0].headers["authorization"],
        "Bearer managed-secret"
    );
    drop(live);
    assert!(
        !service
            .managed_provider_status(&connection.source)
            .await
            .unwrap()
            .unwrap()
            .active
    );
    assert!(service.list_provider_models(request).await.unwrap()[0]
        .error
        .is_some());
    assert!(service
        .run_settings_action(action("providers", Some(&id), "test", None, json!({})))
        .await
        .is_err());
    assert_eq!(server.listing_requests().len(), 1);
    let revision = config.providers().unwrap().revision;
    let next = service
        .bind_managed_provider(connection.clone())
        .await
        .unwrap();
    assert_eq!(next.provider_id, id);
    assert_eq!(config.providers().unwrap().revision, revision);
    drop(next);
    assert!(service
        .remove_managed_provider(connection.source.clone())
        .await
        .unwrap());
    assert!(!service
        .remove_managed_provider(connection.source)
        .await
        .unwrap());
    assert_eq!(
        config.providers().unwrap().providers[0],
        snapshot.providers[0]
    );
    done(service, paths);
}

#[tokio::test]
async fn rebinding_keeps_user_choices_and_removal_only_affects_the_matching_source() {
    let (service, paths, config) = service_with_config("moving-model", |_, config| {
        configure_test_provider(config, "http://127.0.0.1:9", None)
    });
    let mut connection = gateway("org.example.a", "http://127.0.0.1:10001/v1");
    let b = gateway("org.example.b", "http://127.0.0.1:10002/v1");
    let first = service
        .bind_managed_provider(connection.clone())
        .await
        .unwrap();
    let id = first.provider_id.clone();
    let other = service.bind_managed_provider(b.clone()).await.unwrap();
    assert_ne!(other.provider_id, id);
    let mut registry = config.providers().unwrap();
    registry = service
        .set_provider_enabled(AgentProviderEnabledRequest {
            provider_id: id.clone(),
            enabled: false,
            expected_revision: registry.revision,
        })
        .await
        .unwrap();
    config
        .mutate_providers(registry.revision, |current| {
            let p = &mut current.providers[1];
            p.api_token = Some("local".into());
            p.models.insert(
                "choice".into(),
                AgentModelOverrideSettings {
                    context_window_tokens: Some(64000),
                    ..Default::default()
                },
            );
            Ok(())
        })
        .unwrap();
    drop(first);
    connection.protocol = AgentModelProtocol::ChatCompletions;
    connection.base_url = "http://127.0.0.1:10003/v1".into();
    let moved = service
        .bind_managed_provider(connection.clone())
        .await
        .unwrap();
    assert_eq!(moved.provider_id, id);
    let after = config.providers().unwrap();
    assert_eq!(after.model_policy, registry.model_policy);
    assert_eq!(after.default_provider_id, registry.default_provider_id);
    let row = &after.providers[1];
    assert_eq!(row.protocol, connection.protocol);
    assert_eq!(row.base_url, connection.base_url);
    assert_eq!(row.api_token.as_deref(), Some("local"));
    assert!(!row.enabled);
    assert_eq!(row.models["choice"].context_window_tokens, Some(64000));
    assert!(service
        .delete_provider(AgentProviderDeleteRequest {
            provider_id: id,
            expected_revision: after.revision
        })
        .await
        .is_err());
    drop(moved);
    service
        .remove_managed_provider(connection.source)
        .await
        .unwrap();
    let remaining = config.providers().unwrap().providers;
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[1].id, other.provider_id);
    assert!(
        service
            .managed_provider_status(&b.source)
            .await
            .unwrap()
            .unwrap()
            .active
    );
    drop(other);
    done(service, paths);
}

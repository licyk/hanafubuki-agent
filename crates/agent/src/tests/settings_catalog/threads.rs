use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn thread_settings_are_opt_in_with_separate_incoming_and_outgoing_keys() {
    let (service, paths, _) = service_with_config("thread-pairing", |_, _| {});
    let catalog = service.settings_catalog().await.unwrap();
    for id in ["threadNodes", "threadPeers"] {
        let rows = collection(&catalog, id);
        assert!(rows.records.is_empty());
        assert_eq!(rows.revision, Some(0));
        assert_eq!(rows.group, SettingsGroup::Tools);
    }
    let node = service
        .run_settings_action(action(
            "threadNodes",
            None,
            "add",
            Some(0),
            json!({"name":"Studio"}),
        ))
        .await
        .unwrap()
        .record
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    let record = &collection(&catalog, "threadNodes").records[0];
    assert_eq!(record.summary, node);
    let inspect = |key| action("threadNodes", Some(&node), key, Some(1), json!({}));
    assert_eq!(
        service
            .run_settings_action(inspect("identity"))
            .await
            .unwrap()
            .message
            .as_ref(),
        Some(&node)
    );
    for key in ["socket", "websocket"] {
        assert!(service.run_settings_action(inspect(key)).await.is_err());
    }
    assert!(collection(&catalog, "threadNodes")
        .actions
        .iter()
        .filter(|a| matches!(a.id.as_str(), "save" | "add"))
        .all(|a| a.confirm));
    for key in ["enabled", "socketEnabled", "websocketEnabled"] {
        assert_eq!(record.values[key].to_json(), false);
    }
    assert!(service
        .run_settings_action(action(
            "threadNodes",
            Some(&node),
            "save",
            Some(1),
            json!({"nodeId":"forged"})
        ))
        .await
        .is_err());
    service
        .run_settings_action(action(
            "threadNodes",
            Some(&node),
            "select",
            Some(1),
            json!({}),
        ))
        .await
        .unwrap();
    let peer = Some("office");
    let token = "test-outbound";
    let values = json!({"name":"office","nodeId":"c".repeat(32),"localNode":node,"enabled":true,
        "allowOutgoing":true,"outgoing.send":true,"allowIncoming":true,"incoming.read":true,
        "connection.tunnelRemotePort":"incomplete", "socketPath":"old draft",
        "connection.mode":"direct","connection.url":"wss://office.example","connection.token":token});
    service
        .run_settings_action(action("threadPeers", None, "add", Some(2), values))
        .await
        .unwrap();
    let issue = service
        .run_settings_action(action("threadPeers", peer, "issue", Some(3), json!({})))
        .await
        .unwrap();
    let key = issue.issued_credential.as_ref().unwrap();
    assert!(issue.message.is_none());
    assert!(!format!("{issue:?}").contains(key));
    let catalog = service.settings_catalog().await.unwrap();
    let record = &collection(&catalog, "threadPeers").records[0];
    assert_eq!(record.state.as_deref(), Some("paired"));
    assert_eq!(record.values["socketPath"].to_json(), "");
    assert_eq!(record.values["outgoing.read"].to_json(), false);
    assert_eq!(record.values["incoming.send"].to_json(), false);
    assert_eq!(record.values["allThreads"].to_json(), false);
    assert_eq!(record.secrets_set, ["connection.token"]);
    assert_eq!(
        catalog
            .secret_field("threadPeers", peer, "connection.token")
            .unwrap()
            .as_deref(),
        Some(token)
    );
    let json = serde_json::to_string(&catalog.for_client()).unwrap();
    assert!(!json.contains(token) && !json.contains(key));
    let rotate = service
        .run_settings_action(action("threadPeers", peer, "issue", Some(4), json!({})))
        .await
        .unwrap();
    assert_ne!(issue.issued_credential, rotate.issued_credential);
    service
        .run_settings_action(action(
            "threadPeers",
            peer,
            "save",
            Some(5),
            json!({"displayName":"Office"}),
        ))
        .await
        .unwrap();
    assert_eq!(
        service
            .settings_catalog()
            .await
            .unwrap()
            .secret_field("threadPeers", peer, "connection.token")
            .unwrap()
            .as_deref(),
        Some(token)
    );
    service
        .run_settings_action(action("threadPeers", peer, "revoke", Some(6), json!({})))
        .await
        .unwrap();
    assert!(service
        .run_settings_action(action("threadPeers", peer, "delete", Some(6), json!({})))
        .await
        .is_err());
    let catalog = service.settings_catalog().await.unwrap();
    assert_eq!(
        collection(&catalog, "threadPeers").records[0]
            .state
            .as_deref(),
        Some("no inbound key")
    );
    service
        .run_settings_action(action(
            "threadPeers",
            peer,
            "save",
            Some(7),
            json!({"connection.token":null, "allowOutgoing":false, "allowIncoming":false,
                "connection.mode":"tunnel", "connection.url": 1, "incoming.send":true,
                "sharedThreads":["invalid"], "outgoing.read":true}),
        ))
        .await
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    let record = &collection(&catalog, "threadPeers").records[0];
    assert_eq!(record.values["incoming.send"].to_json(), false);
    assert_eq!(record.values["outgoing.read"].to_json(), false);
    assert_eq!(record.values["outgoing.send"].to_json(), true);
    assert_eq!(record.values["connection.mode"].to_json(), "direct");
    assert_eq!(
        record.values["connection.url"].to_json(),
        "wss://office.example"
    );
    assert!(service
        .settings_catalog()
        .await
        .unwrap()
        .secret_field("threadPeers", peer, "connection.token")
        .unwrap()
        .is_none());
    service
        .run_settings_action(action(
            "threadNodes",
            Some(&node),
            "delete",
            Some(8),
            json!({}),
        ))
        .await
        .unwrap();
    let catalog = service.settings_catalog().await.unwrap();
    assert!(collection(&catalog, "threadPeers").records.is_empty());
    done(service, paths);
}

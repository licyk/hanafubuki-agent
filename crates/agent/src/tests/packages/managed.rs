use super::*;
use crate::AgentContributionSource;

fn source(id: &str) -> AgentContributionSource {
    AgentContributionSource {
        owner: "test-host".into(),
        id: id.to_owned(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn previous_links_are_dormant_until_their_owner_returns() {
    let id = "review@managed";
    let (service, paths, _) = service_with_config("previous-link", |paths, _| {
        let root = claude_plugin(
            paths,
            "review",
            json!({}),
            Some(json!({"Stop":[{"hooks":[{"type":"command","command":"true"}]}]})),
        );
        write(&root.join("scripts/run"), "first");
        PackageStore::open(plugins_root(paths), ExecutorManager::default())
            .link_managed_directory(&root, &PluginId::parse(id).unwrap(), source("hooks"))
            .unwrap();
    });
    let root = paths.app_data_dir.join("sources/review");
    let dormant = package(&service, id).await;
    assert!(dormant.enabled && !dormant.active);
    assert!(plugin_skill_ids(&service).is_empty());
    assert!(service.hooks_list().await.unwrap().hooks.is_empty());
    assert!(service
        .publish_managed_package(id, root.clone(), source("other"))
        .await
        .is_err());
    let active = service
        .publish_managed_package(id, root.clone(), source("hooks"))
        .await
        .unwrap();
    assert!(active.active);
    assert_eq!(active.hooks_to_trust.len(), 1);
    service.trust_hooks(active.hooks_to_trust).await.unwrap();
    assert!(package(&service, id).await.hooks_to_trust.is_empty());
    assert!(!service
        .suspend_managed_package(id, &source("other"))
        .await
        .unwrap());
    assert!(service
        .suspend_managed_package(id, &source("hooks"))
        .await
        .unwrap());
    assert!(service.hooks_list().await.unwrap().hooks.is_empty());
    assert!(plugin_skill_ids(&service).is_empty());
    write(&root.join("scripts/run"), "edited");
    let content = service
        .publish_managed_package(id, root, source("hooks"))
        .await
        .unwrap();
    assert_eq!(content.hooks_to_trust.len(), 1);
    finish(service, paths).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn publishing_and_suspending_preserve_independent_user_choices() {
    let (service, paths, _) = service_with_config("multiple-links", |_, _| {});
    let a = claude_plugin(&paths, "a", json!({}), None);
    let b = claude_plugin(&paths, "b", json!({}), None);
    let id = "a@managed";
    service
        .publish_managed_package(id, a.clone(), source("a"))
        .await
        .unwrap();
    service
        .publish_managed_package("b@managed", b, source("b"))
        .await
        .unwrap();
    assert_eq!(plugin_skill_ids(&service).len(), 2);
    service.set_package_enabled(id, false).await.unwrap();
    assert!(service
        .suspend_managed_package(id, &source("a"))
        .await
        .unwrap());
    assert!(!service.set_package_enabled(id, true).await.unwrap().active);
    service.set_package_enabled(id, false).await.unwrap();
    for _ in 0..2 {
        let status = service
            .publish_managed_package(id, a.clone(), source("a"))
            .await
            .unwrap();
        assert!(!status.enabled && !status.active);
    }
    assert_eq!(plugin_skill_ids(&service), ["plugin:b@managed:search"]);
    assert!(service.set_package_enabled(id, true).await.unwrap().active);
    service.uninstall_package(id, false).await.unwrap();
    assert!(!service
        .suspend_managed_package(id, &source("a"))
        .await
        .unwrap());
    assert!(a.exists());
    assert_eq!(plugin_skill_ids(&service), ["plugin:b@managed:search"]);
    finish(service, paths).await;
}

use crate::extensions::*;
use crate::test_support::{service_with_host, test_host};
use crate::{AgentPluginDescriptor, AgentPluginGroup, AgentPluginRow};
use hanafubuki_agent_contracts::{CancellationToken, Register};
use kardia_core::{Context, Inject, PluginDef, Service};
use std::sync::Arc;

#[tokio::test]
async fn embedded_action_is_revoked_during_a_call_and_returns_after_remount() {
    let started = Arc::new(tokio::sync::Notify::new());
    let finish = Arc::new(tokio::sync::Notify::new());
    let (agent, paths, _) = service_with_host(
        "extension-action",
        |paths| {
            let mut host = test_host(paths);
            let started = started.clone();
            let finish = finish.clone();
            let plugin = PluginDef::new(move |ctx: Context, _| {
                let started = started.clone();
                let finish = finish.clone();
                async move {
                    ctx.get::<UserActionRegistry>()?.register(UserAction {
                        descriptor: ActionDescriptor {
                            id: ActionId {
                                owner: "reports".into(),
                                local_id: "summary".into(),
                            },
                            title: "Summary".into(),
                            input: ActionInput::None,
                            placements: vec![ActionPlacement::Slash],
                        },
                        invoke: Arc::new(move |_| {
                            let started = started.clone();
                            let finish = finish.clone();
                            Box::pin(async move {
                                started.notify_one();
                                finish.notified().await;
                                Ok(ExtensionReport {
                                    title: "Finished".into(),
                                    pages: vec![],
                                })
                            })
                        }),
                    })?;
                    Ok(())
                }
            })
            .name("reports")
            .inject(Inject::new().with(UserActionRegistry::NAME));
            host.plugins.push((
                AgentPluginRow::unconfigured(AgentPluginGroup::Capability, plugin),
                AgentPluginDescriptor::new("reports", "Test reports"),
            ));
            host
        },
        |_, _| {},
    );
    let mut changes = agent.subscribe_extensions();
    let catalog = agent.extension_catalog().await;
    let id = &catalog.actions[0].id;
    assert_eq!(id.owner, "reports");
    changes.borrow_and_update();
    let context = || ActionContext {
        session: None,
        argument: ActionArgument::None,
        cancellation: CancellationToken::default(),
    };
    let invoke = agent.invoke_extension(catalog.revision, id, context());
    let disable = async {
        started.notified().await;
        agent
            .set_plugin_enabled("reports".into(), false)
            .await
            .unwrap();
        changes.changed().await.unwrap();
        assert!(agent.extension_catalog().await.actions.is_empty());
        finish.notify_one();
    };
    let (report, ()) = tokio::join!(invoke, disable);
    assert_eq!(report.unwrap().title, "Finished");
    agent
        .set_plugin_enabled("reports".into(), true)
        .await
        .unwrap();
    changes.changed().await.unwrap();
    let new = agent.extension_catalog().await;
    assert_eq!(new.actions, catalog.actions);
    assert!(agent
        .invoke_extension(catalog.revision, id, context())
        .await
        .is_err());
    agent
        .shutdown_plugins(std::time::Instant::now() + std::time::Duration::from_secs(7))
        .await;
    std::fs::remove_dir_all(paths.app_data_dir).unwrap();
}

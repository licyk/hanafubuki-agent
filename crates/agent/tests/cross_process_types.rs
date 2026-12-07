//! The types the interface reads from an Agent it drives cross a process, so
//! each must survive the round trip: what this machine writes, another reads
//! back as the same value.
//!
//! A type that only serialises is a type the remote interface cannot name,
//! which is why the app-server's answers stayed unreadable until now. This
//! test is the contract that keeps it that way: every type below is written
//! and read back, and a missing `Deserialize` fails to compile rather than
//! failing at a connection.

use hanafubuki_agent::test_support::{service_with_host, test_host};
use hanafubuki_agent::{
    AgentEvent, AgentMarketplace, AgentPackageStatus, AgentPluginStatus, AgentSessionMode,
    AgentSettingsView, McpApplicationSnapshot, SkillCatalogSnapshot,
};

/// Where two JSON documents first differ, as a path.
fn first_difference(a: &serde_json::Value, b: &serde_json::Value, at: String) -> String {
    use serde_json::Value;
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (key, value) in x {
                let path = format!("{at}.{key}");
                match y.get(key) {
                    Some(other) => {
                        if value != other {
                            return first_difference(value, other, path);
                        }
                    }
                    None => return format!("{path}: only in the first"),
                }
            }
            format!("{at}: no difference found")
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (index, (left, right)) in x.iter().zip(y).enumerate() {
                if left != right {
                    return first_difference(left, right, format!("{at}[{index}]"));
                }
            }
            format!("{at}: no difference found")
        }
        (x, y) => format!("{at}: {x} != {y}"),
    }
}

/// Writes `value` and reads it back.
fn round_trip<T>(value: &T) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned,
{
    let json = serde_json::to_value(value).expect("a value serialises");
    serde_json::from_value(json).expect("what it serialised reads back")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_statuses_the_interface_reads_survive_a_round_trip() {
    let (service, _paths, _config) = service_with_host("cross-process-types", test_host, |_, _| {});
    service.start_plugins().await;

    // The plugin rows: what `/plugins` and the settings center are built
    // from, with their options and contributions.
    let plugins: Vec<AgentPluginStatus> = service.plugin_status();
    assert!(!plugins.is_empty(), "the Agent has rows");
    let before = serde_json::to_value(&plugins).unwrap();
    let after = serde_json::to_value(round_trip(&plugins)).unwrap();
    if before != after {
        panic!(
            "the rows differ after a round trip:\n{}",
            first_difference(&before, &after, String::new())
        );
    }

    // The packages and the marketplaces they come from.
    let packages: Vec<AgentPackageStatus> = service.packages().await.unwrap();
    assert_eq!(round_trip(&packages), packages);
    let marketplaces: Vec<AgentMarketplace> = service.marketplaces().await.unwrap();
    assert_eq!(round_trip(&marketplaces), marketplaces);

    // The Skills, the MCP servers' status and the settings view.
    let skills: SkillCatalogSnapshot = service.list_skills().unwrap();
    assert_eq!(round_trip(&skills), skills);
    let mcp: McpApplicationSnapshot = service.mcp_snapshot().await.unwrap();
    assert_eq!(round_trip(&mcp), mcp);
    let settings: AgentSettingsView = service.settings_view().await.unwrap();
    let before = serde_json::to_value(&settings).unwrap();
    assert_eq!(serde_json::to_value(round_trip(&settings)).unwrap(), before);

    hanafubuki_agent::test_support::shutdown_service(service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_session_a_peer_serves_survives_a_round_trip() {
    let (service, _paths, _config) =
        service_with_host("cross-process-session", test_host, |_, _| {});
    service.start_plugins().await;
    // A session needs a Provider, as any turn does.
    hanafubuki_agent::test_support::configure_test_provider(&_config, "http://127.0.0.1:1", None);
    let (service, _paths, _config) =
        service_with_host("cross-process-session", test_host, |_, config| {
            hanafubuki_agent::test_support::configure_test_provider(
                config,
                "http://127.0.0.1:1",
                None,
            );
        });
    service.start_plugins().await;
    let session = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();
    let before = serde_json::to_value(&session).unwrap();
    assert_eq!(serde_json::to_value(round_trip(&session)).unwrap(), before);
    hanafubuki_agent::test_support::shutdown_service(service).await;
}

/// The events a remote turn reports are the local ones, so the one that
/// carries a turn's start must read back as it was written.
#[test]
fn an_event_carries_both_ways() {
    let event = AgentEvent {
        session_id: hanafubuki_agent::AgentSessionId::new(1),
        turn_id: Some(hanafubuki_agent::AgentTurnId::new(2)),
        generation: hanafubuki_agent::AgentGeneration::new(1),
        sequence: hanafubuki_agent::AgentEventSequence::new(3),
        activity: None,
        kind: hanafubuki_agent::AgentEventKind::TurnStarted { role: None },
    };
    assert_eq!(round_trip(&event), event);
}

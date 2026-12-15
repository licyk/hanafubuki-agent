use std::fs;

use super::*;
use crate::{AGENT_CREDENTIAL_FILES, AGENT_THREAD_PEERS_FILE};

fn pair(directory: &mut ThreadDirectory) -> Result<(), String> {
    directory.nodes.push(ThreadNode {
        name: "Studio".into(),
        node_id: "a".repeat(32),
        enabled: true,
        ..Default::default()
    });
    directory.peers.push(ThreadPeer {
        name: "tablet".into(),
        node_id: "b".repeat(32),
        local_node: "a".repeat(32),
        enabled: true,
        allow_outgoing: true,
        connection: RemoteConfig {
            url: "wss://office.example/thread".into(),
            token: Some("owner-only-token".into()),
            ..Default::default()
        },
        ..Default::default()
    });
    Ok(())
}

#[test]
fn a_revocation_is_visible_across_runtimes_and_a_stale_writer_cannot_restore_it() {
    let home = tempfile::tempdir().unwrap();
    let a = AgentConfig::new(home.path());
    let b = AgentConfig::new(home.path());
    assert_eq!(a.thread_directory().unwrap(), ThreadDirectory::default());
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
    a.update_thread_directory(0, pair).unwrap();
    let original = b.thread_directory().unwrap();
    assert!(original.peers[0].can_dial());
    assert!(!format!("{original:?}").contains("owner-only-token"));
    a.update_thread_directory(1, |dir| {
        dir.peers[0].connection.token = None;
        Ok(())
    })
    .unwrap();
    assert!(!b.thread_directory().unwrap().peers[0].can_dial());
    assert!(b
        .update_thread_directory::<()>(1, |_| panic!("stale"))
        .is_err());
    let file = home.path().join(AGENT_THREAD_PEERS_FILE);
    assert!(!fs::read_to_string(&file)
        .unwrap()
        .contains("owner-only-token"));
    assert!(AGENT_CREDENTIAL_FILES.contains(&AGENT_THREAD_PEERS_FILE));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn parallel_writers_serialize_the_revision_check() {
    let home = tempfile::tempdir().unwrap();
    let start = std::sync::Arc::new(std::sync::Barrier::new(2));
    let workers = [0, 1].map(|_| {
        let config = AgentConfig::new(home.path());
        let start = start.clone();
        std::thread::spawn(move || {
            start.wait();
            config.update_thread_directory(0, pair)
        })
    });
    let results = workers.map(|task| task.join().unwrap());
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(results
        .into_iter()
        .find_map(Result::err)
        .unwrap()
        .contains("changed"));
}

#[test]
fn a_bad_peer_does_not_drop_other_grants_or_print_private_values() {
    let home = tempfile::tempdir().unwrap();
    let config = AgentConfig::new(home.path());
    config.update_thread_directory(0, pair).unwrap();
    let path = home.path().join(AGENT_THREAD_PEERS_FILE);
    let mut text = fs::read_to_string(&path).unwrap();
    text.push_str("\n[[peers]]\nname = 'broken'\nconnection.mode = 'private-value'\n");
    fs::write(&path, text).unwrap();
    let directory = config.thread_directory().unwrap();
    assert_eq!(directory.peers.len(), 1);
    assert!(directory.peers[0].can_dial());
    assert_eq!(config.recoveries().len(), 1);
    assert!(!format!("{:?}", config.recoveries()).contains("private-value"));
    assert_eq!(
        fs::read_dir(home.path().join(".recovery")).unwrap().count(),
        1
    );
    assert_eq!(config.thread_directory().unwrap(), directory);
    assert_eq!(config.recoveries().len(), 1);
}

#[test]
fn invalid_endpoints_are_refused_only_for_the_selected_mode() {
    let home = tempfile::tempdir().unwrap();
    let config = AgentConfig::new(home.path());
    for endpoint in [
        "ws://office.example",
        "wss://info@server",
        "wss://server?token=x",
    ] {
        assert!(config
            .update_thread_directory(0, |dir| {
                pair(dir)?;
                dir.peers[0].connection.url = endpoint.into();
                Ok(())
            })
            .is_err());
    }
    assert!(config
        .update_thread_directory(0, |dir| {
            pair(dir)?;
            dir.nodes[0].websocket_enabled = true;
            dir.nodes[0].websocket_address = "0.0.0.0:4321".into();
            Ok(())
        })
        .is_err());
    config
        .update_thread_directory(0, |dir| {
            pair(dir)?;
            let connection = &mut dir.peers[0].connection;
            connection.mode = RemoteMode::Tunnel;
            connection.tunnel_host = "node-b".into();
            connection.url = "unused draft".into();
            Ok(())
        })
        .unwrap();
    assert!(config
        .update_thread_directory(1, |dir| {
            dir.peers[0].connection.tunnel_destination = Some("192.0.2.11".into());
            Ok(())
        })
        .is_err());
}

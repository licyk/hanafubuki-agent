//! Management actions available to the owner through the trusted settings
//! interface. A collaboration connection cannot access this catalog.
mod fields;

use hanafubuki_agent_config::thread_peers::{ThreadDirectory, ThreadPeer};
use hanafubuki_agent_config::{AgentConfig, SettingsGroup};
use hanafubuki_agent_foundation::blocking::run_blocking_operation;
use sha2::{Digest, Sha256};

use super::record::{merged, record_of};
use super::{
    AgentApplicationService, SettingsAction, SettingsActionOutcome, SettingsActionRequest,
    SettingsCollection,
};

pub(super) const NODES: &str = "threadNodes";
pub(super) const PEERS: &str = "threadPeers";

pub(super) async fn collections(service: &AgentApplicationService) -> [SettingsCollection; 2] {
    let config = service.config.clone();
    let result =
        run_blocking_operation(service.blocking.as_ref(), "read thread grants", move || {
            config.thread_directory()
        })
        .await
        .and_then(|r| r);
    let mut nodes =
        SettingsCollection::new(NODES, "Thread nodes", SettingsGroup::Tools, fields::nodes())
            .with_actions(vec![
                SettingsAction::collection("add", "Add a node").confirmed(),
                SettingsAction::record("save", "Save node").confirmed(),
                SettingsAction::record("identity", "View node ID"),
                SettingsAction::record("socket", "View active socket address"),
                SettingsAction::record("websocket", "View active loopback address"),
                SettingsAction::record("select", "Use on next launch"),
                SettingsAction::record("disable", "Disable now"),
                SettingsAction::record("delete", "Delete node and its pairings").confirmed(),
            ]);
    let mut peers =
        SettingsCollection::new(PEERS, "Thread peers", SettingsGroup::Tools, Vec::new())
            .with_actions(vec![
                SettingsAction::collection("add", "Pair a peer").confirmed(),
                SettingsAction::record("save", "Save pairing and permissions").confirmed(),
                SettingsAction::record("test", "Test connection"),
                SettingsAction::record("issue", "Issue or rotate inbound key").confirmed(),
                SettingsAction::record("revoke", "Revoke inbound key"),
                SettingsAction::record("disable", "Disable now"),
                SettingsAction::record("delete", "Delete pairing").confirmed(),
            ]);
    let directory = match result {
        Ok(data) => data,
        Err(error) => return [nodes.unavailable(&error), peers.unavailable(error)],
    };
    nodes.revision = Some(directory.revision);
    peers.revision = nodes.revision;
    peers.record = fields::peers(&directory);
    service.driver.threads.refresh_peers(&directory);
    let (selected, listeners) = service.driver.threads.status();
    for node in &directory.nodes {
        let mut record = record_of(&node.node_id, &node.name, node, &nodes.record);
        record.summary = node.node_id.clone();
        record.state = Some(
            if !node.enabled {
                "off"
            } else if directory.active_node_id.as_ref() == Some(&node.node_id) {
                "startup"
            } else {
                "enabled"
            }
            .into(),
        );
        if let Some(current) = selected
            .as_ref()
            .filter(|current| current.node_id == node.node_id)
        {
            let mut addresses = Vec::new();
            let mut issues = Vec::new();
            for endpoint in [&listeners.socket, &listeners.websocket]
                .into_iter()
                .flatten()
            {
                match endpoint {
                    Ok(address) => addresses.push(address.as_str()),
                    Err(reason) => issues.push(reason.as_str()),
                }
            }
            if !addresses.is_empty() {
                record
                    .summary
                    .push_str(&format!(" · {}", addresses.join(" · ")));
            }
            if !issues.is_empty() {
                record.issue = Some(issues.join(" · "));
            }
            if node.enabled {
                record.state = Some(
                    if current == node {
                        "current"
                    } else {
                        "restart required"
                    }
                    .into(),
                );
            }
        }
        nodes.records.push(record);
    }
    for peer in &directory.peers {
        let mut record = record_of(&peer.name, &peer.name, peer, &peers.record);
        record.summary = format!("{} · {}", peer.display_name, peer.node_id);
        record.state = Some(
            if !peer.enabled {
                "off"
            } else if peer.token_digest.is_some() {
                "paired"
            } else {
                "no inbound key"
            }
            .into(),
        );
        if peer.enabled && peer.allow_outgoing {
            if !peer.can_dial() {
                record.issue = Some("Missing outbound pairing key".into());
            } else if let Some(result) = service.driver.threads.last_peer_status(&peer.name) {
                match result {
                    Ok(identity) => record.summary.push_str(&format!(
                        " · v{} · {}",
                        identity.version, identity.instance_id
                    )),
                    Err(reason) => record.issue = Some(reason),
                }
            }
        }
        peers.records.push(record);
    }
    [nodes, peers]
}

pub(super) async fn run(
    service: &AgentApplicationService,
    request: SettingsActionRequest,
) -> Result<SettingsActionOutcome, String> {
    if request.collection == NODES
        && matches!(request.action.as_str(), "identity" | "socket" | "websocket")
    {
        let id = request.record_id()?;
        let directory = service.thread_directory().await?;
        if request.revision()? != directory.revision || directory.node(id).is_none() {
            return Err("Thread settings changed. Refresh before inspecting the node.".into());
        }
        let message = if request.action == "identity" {
            id.to_owned()
        } else {
            let (current, listeners) = service.driver.threads.status();
            if !current.is_some_and(|node| node.node_id == id) {
                return Err("Select this node and restart the host to listen.".into());
            }
            let address = if request.action == "socket" {
                listeners.socket
            } else {
                listeners.websocket
            };
            address.ok_or("Listener is off. Enable it and restart the host.")??
        };
        return Ok(SettingsActionOutcome {
            message: Some(message),
            ..Default::default()
        });
    }
    if request.collection == PEERS && request.action == "test" {
        let message = service
            .test_thread_peer(request.record_id()?, request.revision()?)
            .await?;
        return Ok(SettingsActionOutcome {
            message: Some(message),
            ..Default::default()
        });
    }
    let config = service.config.clone();
    let (outcome, directory) =
        run_blocking_operation(service.blocking.as_ref(), "edit thread grants", move || {
            config.update_thread_directory(request.revision()?, |directory| {
                let outcome = if request.collection == NODES {
                    edit_node(directory, &config, &request)
                } else {
                    edit_peer(directory, &request)
                }?;
                Ok((outcome, directory.clone()))
            })
        })
        .await??;
    service.driver.threads.refresh_peers(&directory);
    service.driver.threads.changes.send_replace(());
    Ok(outcome)
}

fn edit_node(
    directory: &mut ThreadDirectory,
    config: &AgentConfig,
    request: &SettingsActionRequest,
) -> Result<SettingsActionOutcome, String> {
    let mut outcome = SettingsActionOutcome::default();
    if request.action == "add" {
        let mut node = merged::<hanafubuki_agent_config::thread_peers::ThreadNode>(
            &fields::node_template(),
            &fields::nodes(),
            &request.values,
        )?;
        node.node_id = uuid::Uuid::new_v4().simple().to_string();
        if node.socket_path.is_empty() {
            node.socket_path = config.thread_socket_path(&node.node_id);
        }
        outcome.record = Some(node.node_id.clone());
        directory.nodes.push(node);
        return Ok(outcome);
    }
    let id = request.record_id()?;
    let index = directory
        .nodes
        .iter()
        .position(|node| node.node_id == id)
        .ok_or("Unknown thread node")?;
    match request.action.as_str() {
        "save" => {
            directory.nodes[index] =
                merged(&directory.nodes[index], &fields::nodes(), &request.values)?
        }
        "select" => directory.active_node_id = Some(id.into()),
        "disable" => directory.nodes[index].enabled = false,
        "delete" => {
            if directory.active_node_id.as_deref() == Some(id) {
                directory.active_node_id = None;
            }
            directory.peers.retain(|peer| peer.local_node != id);
            directory.nodes.remove(index);
        }
        _ => return request.unknown_action(),
    }
    Ok(outcome)
}

fn edit_peer(
    directory: &mut ThreadDirectory,
    request: &SettingsActionRequest,
) -> Result<SettingsActionOutcome, String> {
    let mut outcome = SettingsActionOutcome::default();
    if request.action == "add" {
        let peer = update_peer(directory, &fields::peer_template(), request)?;
        outcome.record = Some(peer.name.clone());
        directory.peers.push(peer);
        return Ok(outcome);
    }
    let id = request.record_id()?;
    let index = directory
        .peers
        .iter()
        .position(|peer| peer.name == id)
        .ok_or("Unknown thread peer")?;
    match request.action.as_str() {
        "save" => {
            let peer = update_peer(directory, &directory.peers[index], request)?;
            if peer.name != id {
                outcome.record = Some(peer.name.clone());
            }
            directory.peers[index] = peer;
        }
        "issue" => {
            let token = format!(
                "hfth_{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            );
            directory.peers[index].token_digest =
                Some(hex::encode(Sha256::digest(token.as_bytes())));
            outcome.issued_credential = Some(token);
        }
        "revoke" => directory.peers[index].token_digest = None,
        "disable" => directory.peers[index].enabled = false,
        "delete" => {
            directory.peers.remove(index);
        }
        _ => return request.unknown_action(),
    }
    Ok(outcome)
}

fn update_peer(
    directory: &ThreadDirectory,
    old: &ThreadPeer,
    request: &SettingsActionRequest,
) -> Result<ThreadPeer, String> {
    let mut peer: ThreadPeer = merged(old, &fields::peers(directory), &request.values)?;
    if peer.node_id != old.node_id || peer.local_node != old.local_node {
        peer.token_digest = None;
        if !request.values.contains_key("connection.token") {
            peer.connection.token = None;
        }
    }
    if peer
        .connection
        .token
        .as_deref()
        .is_some_and(|value| value.trim().is_empty())
    {
        peer.connection.token = None;
    }
    Ok(peer)
}

//! Outbound calls use only the owner's named peer and verify its stable
//! identity. Planning sees aliases and capabilities, never credentials.
use super::super::AgentApplicationService;
use super::*;
use hanafubuki_agent_app_server_client::{ThreadCallError, ThreadClient};
use hanafubuki_agent_app_server_protocol::threads::{
    ThreadCall, ThreadChange, ThreadHandshake, ThreadReply, ThreadRequest, ThreadRights,
};
use hanafubuki_agent_config::thread_peers::{ThreadDirectory, ThreadPeer};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadRoute {
    pub peer: String,
    pub node_id: String,
    pub permissions: ThreadRights,
    /// Private comparison key for an approved route, including its transport.
    #[serde(skip)]
    pub binding: String,
}

impl ThreadRoute {
    fn from_peer(peer: &ThreadPeer) -> Self {
        let endpoint = serde_json::to_vec(&(&peer.local_node, &peer.node_id, peer.endpoint()))
            .unwrap_or_default();
        Self {
            peer: peer.name.clone(),
            node_id: peer.node_id.clone(),
            permissions: peer.outgoing,
            binding: hex::encode(Sha256::digest(endpoint)),
        }
    }

    pub(crate) fn address(&self, thread_id: u64) -> ThreadAddress {
        ThreadAddress {
            peer: Some(self.peer.clone()),
            node_id: Some(self.node_id.clone()),
            thread_id,
        }
    }

    fn project(&self, view: &mut ThreadView) {
        view.address = self.address(view.address.thread_id);
        if !self.permissions.read {
            view.answer = None;
        }
        if !self.permissions.list && !self.permissions.read {
            view.title = None;
            view.workspace = None;
            view.updated_at = None;
        }
        if !self.permissions.wait && !self.permissions.list && !self.permissions.read {
            view.state = ThreadState::Unknown;
            view.cursor.clear();
            if let Some(receipt) = &mut view.receipt {
                receipt.turn_id = None;
            }
        }
    }

    pub(crate) fn status(
        &self,
        thread_id: u64,
        state: ThreadState,
        receipt: Option<ThreadReceipt>,
    ) -> ThreadView {
        ThreadView {
            address: self.address(thread_id),
            state,
            cursor: String::new(),
            receipt,
            title: None,
            workspace: None,
            updated_at: None,
            outcome: None,
            answer: None,
            delivery_error: None,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Links(Arc<Mutex<Pool>>);

#[derive(Default)]
struct Pool {
    routes: Vec<ThreadRoute>,
    clients: BTreeMap<String, Arc<ThreadClient>>,
    results: BTreeMap<String, std::result::Result<ThreadHandshake, String>>,
}

impl ThreadRuntime {
    pub(crate) fn refresh_peers(&self, directory: &ThreadDirectory) {
        let node = self.selected().filter(|n| {
            directory
                .node(&n.node_id)
                .is_some_and(|current| current.enabled)
        });
        let routes: Vec<_> = directory
            .peers
            .iter()
            .filter(|peer| {
                peer.can_dial() && node.as_ref().is_some_and(|n| peer.local_node == n.node_id)
            })
            .map(ThreadRoute::from_peer)
            .collect();
        let mut pool = self.peers.0.lock();
        if pool.routes != routes {
            for route in std::mem::replace(&mut pool.routes, routes) {
                if !pool.routes.contains(&route) {
                    pool.clients.remove(&route.peer);
                    pool.results.remove(&route.peer);
                }
            }
        }
    }

    pub(crate) fn routes(&self) -> Vec<ThreadRoute> {
        self.peers.0.lock().routes.clone()
    }

    pub(crate) fn disconnect(&self) {
        self.peers.0.lock().clients.clear();
    }

    pub(crate) fn last_peer_status(
        &self,
        alias: &str,
    ) -> Option<std::result::Result<ThreadHandshake, String>> {
        self.peers.0.lock().results.get(alias).cloned()
    }
}

impl AgentApplicationService {
    /// A trusted user's connectivity check never asks for a session.
    pub(crate) async fn test_thread_peer(
        &self,
        name: &str,
        revision: u64,
    ) -> std::result::Result<String, String> {
        let directory = self.thread_directory().await?;
        if directory.revision != revision {
            return Err("Thread settings changed. Refresh before testing.".into());
        }
        let peer = directory
            .peers
            .iter()
            .find(|p| p.name == name && p.can_dial())
            .ok_or("Enable outbound access and enter the peer's key first")?;
        if !directory
            .node(&peer.local_node)
            .is_some_and(|node| node.enabled)
        {
            return Err("Local thread node is disabled".into());
        }
        let client = ThreadClient::new(peer.endpoint(), peer.node_id.clone())?;
        let result = client.connect().await.map(|connection| connection.identity);
        self.driver
            .threads
            .peers
            .0
            .lock()
            .results
            .insert(name.into(), result.clone());
        let hello = result?;
        let rights = serde_json::to_value(hello.permissions)
            .map_err(|_| "Could not read thread permissions")?;
        let allowed = rights
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, allowed)| allowed.as_bool() == Some(true))
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Ok(format!(
            "{} · v{} · {} · {}",
            hello.node_id, hello.version, hello.instance_id, allowed
        ))
    }
}

impl ThreadSessions {
    pub(crate) fn runtime(&self) -> &ThreadRuntime {
        &self.driver.threads
    }

    async fn current_peer(&self, route: &ThreadRoute) -> Result<ThreadPeer> {
        let runtime = self.runtime().clone();
        let selected = route.clone();
        self.blocking
            .run("check outbound peer grant", move || {
                let directory = runtime.config.thread_directory().map_err(failed)?;
                runtime.refresh_peers(&directory);
                if !runtime.routes().contains(&selected) {
                    return Err(failed(
                        "The selected peer changed or was disabled. Refresh the thread list.",
                    ));
                }
                directory
                    .peers
                    .into_iter()
                    .find(|peer| peer.name == selected.peer)
                    .ok_or_else(unavailable)
            })
            .await?
    }

    async fn client(&self, route: &ThreadRoute) -> Result<Arc<ThreadClient>> {
        let peer = self.current_peer(route).await?;
        let mut links = self.runtime().peers.0.lock();
        if let Some(client) = links.clients.get(&peer.name) {
            return Ok(client.clone());
        }
        let client = Arc::new(ThreadClient::new(peer.endpoint(), peer.node_id).map_err(failed)?);
        links.clients.insert(peer.name, client.clone());
        Ok(client)
    }

    pub(crate) async fn peer_wait(
        &self,
        source: AgentSessionId,
        route: &ThreadRoute,
        targets: &[hanafubuki_agent_app_server_protocol::threads::WaitTarget],
        timeout_ms: u64,
        cancel: &CancellationToken,
    ) -> Result<hanafubuki_agent_app_server_protocol::threads::ThreadWait> {
        use hanafubuki_agent_app_server_protocol::threads::ThreadWait;
        let call = |request| ThreadCall {
            source_thread_id: source.value(),
            request,
        };
        if route.permissions.wait {
            let reply = self
                .exchange(
                    route,
                    call(ThreadRequest::Wait {
                        targets: targets.to_vec(),
                        timeout_ms,
                    }),
                    cancel,
                )
                .await;
            match reply {
                Ok(ThreadReply::Wait(wait)) => return Ok(wait),
                Ok(_) => return Err(failed("Expected a thread wait result")),
                Err(AgentToolError::Cancelled) => return Err(AgentToolError::Cancelled),
                // The receiver can grant less than the sender requested.
                // A send grant still covers this origin's exact receipts.
                Err(_)
                    if route.permissions.send
                        && targets.iter().all(|t| t.operation_id.is_some())
                        && matches!(self.runtime().last_peer_status(&route.peer),Some(Ok(remote)) if !remote.permissions.wait && remote.permissions.send) =>
                    {}
                Err(error) => return Err(error),
            }
        }
        let mut threads = Vec::new();
        for target in targets {
            let operation_id = target
                .operation_id
                .clone()
                .ok_or_else(|| failed("Send-only access requires an operation ID"))?;
            let response = self
                .exchange(
                    route,
                    call(ThreadRequest::Receipt {
                        thread_id: target.thread_id,
                        operation_id,
                    }),
                    cancel,
                )
                .await?;
            let ThreadReply::Receipt(receipt) = response else {
                return Err(failed("Expected a thread receipt"));
            };
            threads.push(route.status(target.thread_id, ThreadState::Unknown, receipt));
        }
        Ok(ThreadWait {
            threads,
            timed_out: false,
        })
    }

    pub(crate) async fn exchange(
        &self,
        route: &ThreadRoute,
        call: ThreadCall,
        cancel: &CancellationToken,
    ) -> Result<ThreadReply> {
        if !route.permissions.allows(call.request.method()) {
            return Err(failed("Outgoing operation disabled for this peer"));
        }
        let mut changes = self.runtime().changes.subscribe();
        let request = self.exchange_once(route, call);
        tokio::pin!(request);
        loop {
            tokio::select! {
                result=&mut request=>return result,
                _=crate::plugins::wait_for_cancellation(cancel.clone())=>return Err(AgentToolError::Cancelled),
                _=changes.changed()=>{self.current_peer(route).await?;}
                _=tokio::time::sleep(Duration::from_secs(1))=>{self.current_peer(route).await?;}
            }
        }
    }

    async fn exchange_once(&self, route: &ThreadRoute, call: ThreadCall) -> Result<ThreadReply> {
        let client = self.client(route).await?;
        let connection = client.connect().await;
        self.runtime().peers.0.lock().results.insert(
            route.peer.clone(),
            connection
                .as_ref()
                .map(|c| c.identity.clone())
                .map_err(Clone::clone),
        );
        let connection = connection.map_err(|_| {
            failed(format!(
                "Peer {} is offline or rejected the handshake. Check its settings.",
                route.peer
            ))
        })?;
        let sent = match &call.request {
            ThreadRequest::Change {
                change,
                commit: Some(commit),
            } => {
                let target = match change {
                    ThreadChange::Send { thread_id, .. } => Some(*thread_id),
                    _ => None,
                };
                Some((target, commit.operation_id.clone()))
            }
            _ => None,
        };
        let mut answer = match connection.call(call).await {
            Ok(value) => value,
            Err(ThreadCallError::Unconfirmed(_)) if sent.is_some() => {
                let (id, operation_id) = sent.ok_or_else(unavailable)?;
                let Some(id) = id else {
                    return Err(failed(format!("Change unconfirmed at {} for operation {operation_id}. Inspect the target before another request.",route.peer)));
                };
                return Ok(ThreadReply::Changed(route.status(
                    id,
                    ThreadState::Offline,
                    Some(ThreadReceipt {
                        operation_id,
                        delivery: Delivery::Unconfirmed,
                        turn_id: None,
                    }),
                )));
            }
            Err(error) => return Err(failed(error)),
        };
        match &mut answer {
            ThreadReply::List(list) => list.threads.iter_mut().for_each(|v| route.project(v)),
            ThreadReply::Read(page) => route.project(&mut page.thread),
            ThreadReply::Wait(wait) => wait.threads.iter_mut().for_each(|v| route.project(v)),
            ThreadReply::Changed(view) => route.project(view),
            ThreadReply::Preview(preview) if !route.permissions.read && !route.permissions.list => {
                preview.title = None;
            }
            _ => {}
        }
        Ok(answer)
    }
}

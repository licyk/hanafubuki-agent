//! Dedicated, opt-in listeners for a *running* Agent. They never enter
//! AppServer's management or session-control dispatcher.
mod connection;

use crate::transport::{socket, websocket};
use hanafubuki_agent::{AgentApplicationService, ThreadListeners, ThreadNode};
use tokio::sync::{oneshot, watch};

/// The composition owner stops this before shutting down the Agent.
pub struct ThreadServer {
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl ThreadServer {
    /// With no selected node there is no listener, task or network probe.
    /// An error on one address is reported independently in the catalog.
    pub async fn start(
        agent: AgentApplicationService,
        selection: Option<&str>,
    ) -> Result<Option<Self>, String> {
        let Some(node) = agent.select_thread_node(selection).await? else {
            return Ok(None);
        };
        if !node.socket_enabled && !node.websocket_enabled {
            return Ok(None);
        }
        let mut plugins = agent.subscribe_plugins();
        let mut settings = agent.subscribe_thread_settings();
        let mut bindings = Bindings::default();
        bindings.refresh(&agent, &node).await;
        let (stop, mut stopping) = oneshot::channel();
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _=&mut stopping=>break,
                    result=plugins.changed()=>if result.is_err(){break},
                    result=settings.changed()=>if result.is_err(){break},
                }
                bindings.refresh(&agent, &node).await;
            }
            bindings.close().await;
            agent.report_thread_listeners(ThreadListeners::default());
        });
        Ok(Some(Self { stop, task }))
    }

    pub async fn shutdown(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

#[derive(Default)]
struct Bindings {
    socket: Option<socket::Listening>,
    websocket: Option<websocket::Listening>,
    stop: Option<watch::Sender<()>>,
}

impl Bindings {
    async fn refresh(&mut self, agent: &AgentApplicationService, node: &ThreadNode) {
        let enabled = agent.thread_listening_enabled().await;
        if !enabled {
            self.close().await;
            agent.report_thread_listeners(ThreadListeners::default());
            return;
        }
        if self.stop.is_some() {
            return;
        }
        let (stop, receiver) = watch::channel(());
        self.stop = Some(stop);
        let mut listeners = ThreadListeners::default();
        if node.socket_enabled {
            let service = agent.clone();
            let stop = receiver.clone();
            listeners.socket = Some(
                socket::listen(node.socket_path.clone().into(), move |carrier| {
                    connection::serve(service.clone(), carrier, None, stop.clone())
                })
                .await
                .map(|listener| {
                    let path = listener.path.display().to_string();
                    self.socket = Some(listener);
                    path
                }),
            );
        }
        if node.websocket_enabled {
            listeners.websocket = Some(self.bind_websocket(agent.clone(), node, receiver).await);
        }
        agent.report_thread_listeners(listeners);
    }

    async fn bind_websocket(
        &mut self,
        agent: AgentApplicationService,
        node: &ThreadNode,
        stop: watch::Receiver<()>,
    ) -> Result<String, String> {
        let address = node
            .websocket_address
            .parse()
            .map_err(|_| "Invalid thread listener address")?;
        let listener = websocket::listen_tcp(address, 16, move |stream| {
            connection::websocket(agent.clone(), stream, stop.clone())
        })
        .await?;
        let endpoint = format!("ws://{}/", listener.address);
        self.websocket = Some(listener);
        Ok(endpoint)
    }

    async fn close(&mut self) {
        if let Some(listener) = self.websocket.take() {
            listener.stop();
        }
        if let Some(listener) = self.socket.take() {
            listener.close().await;
        }
        if let Some(stop) = self.stop.take() {
            stop.send_replace(());
            // Every carrier owns a receiver until its accepted commit settles.
            stop.closed().await;
        }
    }
}

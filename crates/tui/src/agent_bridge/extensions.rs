use super::AgentBridge;
use crate::app_event::AppEvent;
use hanafubuki_agent_app_server_protocol::extensions::InvokeExtension;

impl AgentBridge {
    pub(crate) fn invoke_extension(
        &self,
        name: String,
        id: uuid::Uuid,
        mut request: InvokeExtension,
    ) {
        let backend = self.backend.clone();
        let sender = self.app_event_tx.clone();
        let session = self.session_id().map(|s| backend.thread_id(s)).transpose();
        self.io.handle().spawn(async move {
            let result = async {
                request.session_id = session?;
                backend.invoke_extension(request).await
            }
            .await;
            sender.send(AppEvent::ExtensionResult(name, id, result));
        });
    }
    pub(crate) fn refresh_extensions(&self) {
        let backend = self.backend.clone();
        let sender = self.app_event_tx.untagged().for_backend(&backend);
        self.io.handle().spawn(async move {
            match backend.extension_catalog().await {
                Ok(catalog) => sender.send(AppEvent::ExtensionCatalog(catalog)),
                Err(error) => sender.send(AppEvent::AgentReply(super::AgentReply::Failed(error))),
            }
        });
    }
}

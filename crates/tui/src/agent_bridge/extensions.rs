use std::sync::Arc;

use super::AgentBridge;
use crate::app_event::AppEvent;
use hanafubuki_agent_app_server_protocol::extensions::InvokeExtension;

impl AgentBridge {
    pub(crate) fn invoke_extension(
        &self,
        choice: Arc<crate::commands::Choice>,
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
            sender.send(AppEvent::ExtensionResult(choice, id, result));
        });
    }
    pub(crate) fn refresh_extensions(&self, opening: uuid::Uuid) {
        let backend = self.backend.clone();
        let sender = self.app_event_tx.untagged().for_backend(&backend);
        self.io.handle().spawn(async move {
            sender.send(AppEvent::ExtensionCatalog(
                opening,
                backend.extension_catalog().await,
            ));
            sender.send(AppEvent::StatusWidgetsCatalog(
                opening,
                backend.status_widgets().await,
            ));
        });
    }
    pub(crate) fn refresh_status_widgets(&self, opening: uuid::Uuid) {
        let backend = self.backend.clone();
        let sender = self.app_event_tx.untagged().for_backend(&backend);
        self.io.handle().spawn(async move {
            sender.send(AppEvent::StatusWidgetsCatalog(
                opening,
                backend.status_widgets().await,
            ));
        });
    }
}

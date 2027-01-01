use super::RemoteAgentService;
use hanafubuki_agent_app_server_protocol::{
    extensions::{
        ActionCatalog, ActionOutcome, InvokeExtension, ListExtensions, ListStatusWidgets,
        StatusWidgetCatalog,
    },
    method,
};

impl RemoteAgentService {
    pub async fn extension_catalog(&self) -> Result<ActionCatalog, String> {
        if self.server().is_some_and(|info| !info.extensions) {
            return Ok(ActionCatalog {
                revision: 0,
                actions: Vec::new(),
            });
        }
        self.request(method::METHOD_EXTENSIONS_LIST, &ListExtensions {})
            .await
    }

    pub async fn status_widgets(&self) -> Result<StatusWidgetCatalog, String> {
        if self.server().is_some_and(|info| !info.extensions) {
            return Ok(StatusWidgetCatalog::default());
        }
        self.request(method::METHOD_STATUS_WIDGETS_LIST, &ListStatusWidgets {})
            .await
    }

    pub async fn invoke_extension(
        &self,
        request: InvokeExtension,
    ) -> Result<ActionOutcome, String> {
        let value: serde_json::Value = self
            .request(method::METHOD_EXTENSIONS_INVOKE, &request)
            .await?;
        ActionOutcome::from_wire(value).map_err(|error| error.to_string())
    }
}

use super::RemoteAgentService;
use hanafubuki_agent_app_server_protocol::{
    extensions::{ActionCatalog, ExtensionReport, InvokeExtension, ListExtensions},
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

    pub async fn invoke_extension(
        &self,
        request: InvokeExtension,
    ) -> Result<ExtensionReport, String> {
        self.request(method::METHOD_EXTENSIONS_INVOKE, &request)
            .await
    }
}

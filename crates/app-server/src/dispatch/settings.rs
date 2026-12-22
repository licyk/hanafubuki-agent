//! Configuration reads and edits on the serving Agent.
use super::*;

impl AppServer {
    pub(super) async fn settings_secret(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let field: hanafubuki_agent_app_server_protocol::settings::SecretField = decode(params)?;
        let catalog = self
            .agent
            .settings_catalog()
            .await
            .map_err(RpcError::internal)?;
        to_value(
            catalog
                .secret_field(&field.group, field.record.as_deref(), &field.key)
                .map_err(RpcError::internal)?,
        )
    }

    pub(super) async fn settings_catalog(&mut self) -> Result<Value, RpcError> {
        let catalog = self
            .agent
            .settings_catalog()
            .await
            .map_err(RpcError::internal)?;
        to_value(catalog.for_client())
    }

    /// The peer's settings as they resolve.
    pub(super) async fn settings_view(&mut self) -> Result<Value, RpcError> {
        let view = self
            .agent
            .settings_view()
            .await
            .map_err(RpcError::internal)?;
        let s = view.settings;
        to_value(
            hanafubuki_agent_app_server_protocol::settings::ClientSettings {
                permission_mode: s.permission_mode,
                memory_enabled: s.memory.enabled,
                models_dev: s.model_metadata.models_dev,
            },
        )
    }

    /// Writes settings **on the peer**, which is what the interface's write
    /// does when it drives one.
    pub(super) async fn settings_write(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let write: hanafubuki_agent::SettingsWrite = decode(params)?;
        let outcome = self
            .agent
            .write_setting_values(write)
            .await
            .map_err(RpcError::internal)?;
        self.settings_changed();
        to_value(outcome)
    }

    /// Runs a settings action **on the peer**.
    pub(super) async fn settings_action(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let request: hanafubuki_agent::SettingsActionRequest = decode(params)?;
        let outcome = self
            .agent
            .run_settings_action(request)
            .await
            .map_err(RpcError::internal)?;
        self.settings_changed();
        to_value(outcome)
    }
}

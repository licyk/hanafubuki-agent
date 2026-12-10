#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::method;
use hanafubuki_agent_settings_types::{AgentTuiPreferences, AgentTuiPreferencesPatch};

pub trait SettingsBackend {
    fn interface_themes(&self) -> BackendFuture<'_, std::collections::BTreeMap<String, Vec<u8>>>;
    fn interface_state(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentInterfaceState>;
    fn patch_interface_state(
        &self,
        patch: hanafubuki_agent_client_types::AgentInterfacePatch,
    ) -> BackendFuture<'_, ()>;
    fn warnings(
        &self,
        configuration_only: bool,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_foundation::diagnostic::Warning>>;
    fn tui_preferences(&self) -> BackendFuture<'_, AgentTuiPreferences>;
    fn write_tui_preferences(
        &self,
        patch: AgentTuiPreferencesPatch,
    ) -> BackendFuture<'_, AgentTuiPreferences>;
    fn read_secret(
        &self,
        field: hanafubuki_agent_app_server_protocol::settings::SecretField,
    ) -> BackendFuture<'_, Option<String>>;
    fn settings_catalog(&self)
        -> BackendFuture<'_, hanafubuki_agent_client_types::SettingsCatalog>;
    fn settings_view(
        &self,
    ) -> BackendFuture<
        '_,
        hanafubuki_agent_app_server_protocol::settings::ClientSettings<
            hanafubuki_agent_foundation::agent_settings::AgentPermissionMode,
        >,
    >;
    /// Writes settings **on the driven Agent**, and runs an action there.
    fn settings_write(
        &self,
        write: hanafubuki_agent_settings_types::SettingsWrite,
    ) -> BackendFuture<'_, hanafubuki_agent_settings_types::SettingsWriteOutcome>;
    fn settings_action(
        &self,
        request: hanafubuki_agent_client_types::SettingsActionRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::SettingsActionOutcome>;
}

#[cfg(test)]
impl SettingsBackend for Local {
    fn read_secret(
        &self,
        field: hanafubuki_agent_app_server_protocol::settings::SecretField,
    ) -> BackendFuture<'_, Option<String>> {
        Box::pin(async move {
            self.agent.settings_catalog().await?.secret_field(
                &field.group,
                field.record.as_deref(),
                &field.key,
            )
        })
    }

    fn interface_themes(&self) -> BackendFuture<'_, std::collections::BTreeMap<String, Vec<u8>>> {
        Box::pin(async move { self.agent.interface_themes() })
    }
    fn interface_state(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentInterfaceState> {
        Box::pin(async move { Ok(self.agent.interface_state()) })
    }
    fn patch_interface_state(
        &self,
        patch: hanafubuki_agent_client_types::AgentInterfacePatch,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move { self.agent.patch_interface_state(patch) })
    }
    fn warnings(
        &self,
        configuration_only: bool,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_foundation::diagnostic::Warning>> {
        Box::pin(async move {
            Ok(if configuration_only {
                self.agent.config_warnings()
            } else {
                self.agent.warnings().await
            })
        })
    }
    fn tui_preferences(&self) -> BackendFuture<'_, AgentTuiPreferences> {
        Box::pin(async move { self.agent.tui_preferences().await })
    }
    fn write_tui_preferences(
        &self,
        patch: AgentTuiPreferencesPatch,
    ) -> BackendFuture<'_, AgentTuiPreferences> {
        Box::pin(async move { self.agent.write_tui_preferences(patch).await })
    }
    fn settings_catalog(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::SettingsCatalog> {
        Box::pin(async move { self.agent.settings_catalog().await.map(|c| c.for_client()) })
    }

    fn settings_view(
        &self,
    ) -> BackendFuture<
        '_,
        hanafubuki_agent_app_server_protocol::settings::ClientSettings<
            hanafubuki_agent_foundation::agent_settings::AgentPermissionMode,
        >,
    > {
        Box::pin(async move {
            let s = self.agent.settings_view().await?.settings;
            Ok(
                hanafubuki_agent_app_server_protocol::settings::ClientSettings {
                    permission_mode: s.permission_mode,
                    memory_enabled: s.memory.enabled,
                    models_dev: s.model_metadata.models_dev,
                },
            )
        })
    }

    fn settings_write(
        &self,
        write: hanafubuki_agent_settings_types::SettingsWrite,
    ) -> BackendFuture<'_, hanafubuki_agent_settings_types::SettingsWriteOutcome> {
        Box::pin(async move { self.agent.write_setting_values(write).await })
    }

    fn settings_action(
        &self,
        request: hanafubuki_agent_client_types::SettingsActionRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::SettingsActionOutcome> {
        Box::pin(async move { self.agent.run_settings_action(request).await })
    }
}

impl SettingsBackend for Remote {
    fn read_secret(
        &self,
        field: hanafubuki_agent_app_server_protocol::settings::SecretField,
    ) -> BackendFuture<'_, Option<String>> {
        Box::pin(async move {
            self.service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_SETTINGS_SECRET,
                    &field,
                )
                .await
        })
    }

    fn interface_themes(&self) -> BackendFuture<'_, std::collections::BTreeMap<String, Vec<u8>>> {
        Box::pin(async move {
            self.service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_INTERFACE_THEMES,
                    &(),
                )
                .await
        })
    }
    fn interface_state(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentInterfaceState> {
        Box::pin(async move {
            let mut state: hanafubuki_agent_client_types::AgentInterfaceState = self
                .service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_INTERFACE_STATE,
                    &(),
                )
                .await?;
            let a = &mut state.agents;
            a.pinned = a
                .pinned
                .iter()
                .map(|id| self.local_id(id.value()))
                .collect();
            a.hidden = a
                .hidden
                .iter()
                .map(|id| self.local_id(id.value()))
                .collect();
            a.seen = a
                .seen
                .iter()
                .map(|(id, time)| (self.local_id(id.value()), *time))
                .collect();
            Ok(state)
        })
    }
    fn patch_interface_state(
        &self,
        mut patch: hanafubuki_agent_client_types::AgentInterfacePatch,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            for id in patch
                .pinned
                .iter_mut()
                .chain(&mut patch.hidden)
                .map(|(id, _)| id)
                .chain(patch.seen.iter_mut().map(|(id, _)| id))
            {
                *id = hanafubuki_agent_session_types::AgentSessionId::new(self.peer_of(*id)?);
            }
            self.service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_INTERFACE_PATCH,
                    &patch,
                )
                .await
        })
    }
    fn warnings(
        &self,
        configuration_only: bool,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_foundation::diagnostic::Warning>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_DIAGNOSTICS_WARNINGS,
                    &hanafubuki_agent_app_server_protocol::payload::WarningsParams {
                        configuration_only,
                    },
                )
                .await
        })
    }
    fn tui_preferences(&self) -> BackendFuture<'_, AgentTuiPreferences> {
        Box::pin(async move {
            self.service
                .request(method::METHOD_TUI_PREFERENCES, &())
                .await
        })
    }
    fn write_tui_preferences(
        &self,
        patch: AgentTuiPreferencesPatch,
    ) -> BackendFuture<'_, AgentTuiPreferences> {
        Box::pin(async move { self.service.request(method::METHOD_TUI_PATCH, &patch).await })
    }
    fn settings_catalog(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::SettingsCatalog> {
        Box::pin(async move {
            let catalog = self.service.settings_catalog().await?;
            super::remote::decode(catalog)
        })
    }

    fn settings_view(
        &self,
    ) -> BackendFuture<
        '_,
        hanafubuki_agent_app_server_protocol::settings::ClientSettings<
            hanafubuki_agent_foundation::agent_settings::AgentPermissionMode,
        >,
    > {
        Box::pin(async move {
            let view = self.service.settings_view().await?;
            super::remote::decode(view)
        })
    }

    fn settings_write(
        &self,
        write: hanafubuki_agent_settings_types::SettingsWrite,
    ) -> BackendFuture<'_, hanafubuki_agent_settings_types::SettingsWriteOutcome> {
        Box::pin(async move {
            let write = serde_json::to_value(write).map_err(|error| error.to_string())?;
            let outcome = self.service.settings_write(write).await?;
            super::remote::decode(outcome)
        })
    }

    fn settings_action(
        &self,
        request: hanafubuki_agent_client_types::SettingsActionRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::SettingsActionOutcome> {
        Box::pin(async move {
            let request = serde_json::to_value(request).map_err(|error| error.to_string())?;
            let outcome = self.service.settings_action(request).await?;
            super::remote::decode(outcome)
        })
    }
}

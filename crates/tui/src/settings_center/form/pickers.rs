//! The fields whose Enter opens a page of their own: a role, a tool
//! matcher, and the Provider and model a named remote server serves. A
//! server's own list is asked for over a connection to it; a server that
//! cannot be reached still takes a typed id.

use hanafubuki_agent_client_types::SettingsCatalog;
use hanafubuki_agent_foundation::settings::{SettingPicker, SettingSpec, SettingValue};

use super::{Effect, FormPage, FormTarget, Page};

impl FormPage {
    /// The page a picker field opens, when it opens one here.
    ///
    /// A `remoteServers` record's `provider` and `model` are answered by
    /// that server; a tool matcher and a role open their own pages.
    pub(super) fn picker_page(
        &self,
        catalog: &SettingsCatalog,
        spec: &SettingSpec,
        value: Option<&SettingValue>,
        at: usize,
    ) -> Option<Effect> {
        if matches!(spec.picker, Some(SettingPicker::HookToolMatcher))
            && matches!(self.value(catalog, "event"), Some(SettingValue::Text(event)) if matches!(event.as_str(), "PreToolUse" | "PostToolUse"))
        {
            return Some(Effect::Push(Box::new(Page::Tool(
                super::super::tool_picker::ToolPicker::hook_matcher(
                    spec.key.clone(),
                    at,
                    &catalog.tool_choices.agent,
                ),
            ))));
        }
        if matches!(spec.picker, Some(SettingPicker::Role)) {
            let current_role = self.current_role(&spec.key);
            let current = match value {
                Some(SettingValue::Text(value)) => Some(value.as_str()),
                _ => None,
            };
            return Some(Effect::Push(Box::new(Page::Role(
                super::super::role_picker::RolePicker::new(
                    catalog,
                    spec,
                    at,
                    current_role.as_deref(),
                    current,
                ),
            ))));
        }
        let FormTarget::Record { collection, record } = &self.target else {
            return None;
        };
        if collection != crate::agent_bridge::REMOTE_SERVERS_COLLECTION {
            return None;
        }
        let current = match value {
            Some(SettingValue::Text(text)) if !text.is_empty() => Some(text.clone()),
            _ => None,
        };
        match &spec.picker {
            Some(SettingPicker::Provider) => Some(Effect::Push(Box::new(Page::Server(
                super::super::server_picker::ServerPicker::new(
                    spec.key.clone(),
                    at,
                    record.clone(),
                    None,
                    current,
                ),
            )))),
            Some(SettingPicker::Model { provider_key }) => {
                let provider = match self.value(catalog, provider_key) {
                    Some(SettingValue::Text(provider)) if !provider.is_empty() => provider,
                    _ => return None,
                };
                Some(Effect::Push(Box::new(Page::Server(
                    super::super::server_picker::ServerPicker::new(
                        spec.key.clone(),
                        at,
                        record.clone(),
                        Some(provider),
                        current,
                    ),
                ))))
            }
            _ => None,
        }
    }
}

use hanafubuki_agent_config::{
    PluginOptionSchema, SettingChoice, SettingKind, SettingSpec, SettingValue,
};

pub(crate) fn threads_schema() -> PluginOptionSchema {
    let mut mode = SettingSpec::new(
        "localMode",
        "Local thread access",
        SettingKind::Choice {
            values: [
                ("reference", "Read references"),
                ("collaborate", "Collaborate"),
                ("manage", "Manage"),
            ]
            .map(|(key, label)| SettingChoice::new(key, label))
            .into(),
        },
    );
    mode.default = Some(SettingValue::Text("reference".into()));
    mode.summary="Read referenced tasks, list and message other main sessions, or also manage them. Writes require approval.".into();
    let mut peers = SettingSpec::new("peerTools", "Use paired thread nodes", SettingKind::Boolean);
    peers.default = Some(SettingValue::Boolean(false));
    peers.summary="Allow only enabled outgoing thread grants. Configure identities and individual permissions in Thread nodes and Thread peers.".into();
    PluginOptionSchema {
        options: vec![mode, peers],
    }
}

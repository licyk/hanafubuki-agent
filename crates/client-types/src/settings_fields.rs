use hanafubuki_agent_foundation::settings::SettingChoice;
use hanafubuki_agent_model_api::KnownReasoning;

/// The model's reasoning levels as settings choices, with its default marked.
pub fn reasoning_effort_choices(known: &KnownReasoning) -> Vec<SettingChoice> {
    let KnownReasoning::Levels { efforts, default } = known else {
        return Vec::new();
    };
    efforts
        .iter()
        .map(|effort| {
            let label = if Some(effort) == default.as_ref() {
                format!("{effort} (model default)")
            } else {
                effort.to_string()
            };
            SettingChoice::new(effort.as_str(), label)
        })
        .collect()
}

/// `plugins."<id>".settings`.
pub fn package_settings_prefix(id: &str) -> String {
    format!("plugins.{}.settings", quoted_setting_key(id))
}

/// The key a write of settings names the setting `option` of the code of
/// the installed plugin `id` by (`plugins."<id>".settings.<option>`), the
/// option quoted when it is not a bare TOML key.
pub fn package_setting_key(id: &str, option: &str) -> String {
    let bare = !option.is_empty()
        && option
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        format!("{}.{option}", package_settings_prefix(id))
    } else {
        format!(
            "{}.{}",
            package_settings_prefix(id),
            quoted_setting_key(option)
        )
    }
}

/// `name` as one key of a dotted TOML key, quoted: a JSON string is a TOML
/// basic string.
pub fn quoted_setting_key(name: &str) -> String {
    serde_json::Value::String(name.to_string()).to_string()
}

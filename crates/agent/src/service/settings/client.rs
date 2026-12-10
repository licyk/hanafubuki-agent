//! Client projections of settings records and the one-field secret read.
use super::SettingsCatalog;
use hanafubuki_agent_config::SettingValue;

impl SettingsCatalog {
    pub fn for_client(mut self) -> Self {
        for section in &mut self.sections {
            for field in section.settings.iter_mut().filter(|s| s.is_secret()) {
                field.default = None;
                if let Some(state) = section.values.iter_mut().find(|s| s.key == field.key) {
                    state.secret_set = state
                        .value
                        .take()
                        .is_some_and(|v| !matches!(v, SettingValue::Null));
                }
            }
        }
        for group in &mut self.collections {
            for field in group.record.iter_mut().filter(|s| s.is_secret()) {
                field.default = None;
                for record in &mut group.records {
                    record.values.remove(&field.key);
                }
            }
        }
        self
    }

    pub fn secret_field(
        &self,
        group: &str,
        record: Option<&str>,
        key: &str,
    ) -> Result<Option<String>, String> {
        let value = if let Some(id) = record {
            let collection = self
                .collections
                .iter()
                .find(|c| c.id == group && c.record.iter().any(|s| s.key == key && s.is_secret()))
                .ok_or("unknown secret field")?;
            collection
                .records
                .iter()
                .find(|r| r.id == id)
                .ok_or("unknown settings record")?
                .values
                .get(key)
        } else {
            let section = self
                .sections
                .iter()
                .find(|section| {
                    section.id == group
                        && section
                            .settings
                            .iter()
                            .any(|s| s.key == key && s.is_secret())
                })
                .ok_or("unknown secret field")?;
            section
                .values
                .iter()
                .find(|v| v.key == key)
                .and_then(|v| v.value.as_ref())
        };
        match value {
            Some(SettingValue::Text(text)) => Ok(Some(text.clone())),
            None | Some(SettingValue::Null) => Ok(None),
            _ => Err("the field does not contain secret text".into()),
        }
    }
}

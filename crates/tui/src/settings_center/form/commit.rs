// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Review and submission for fields written together.
use super::{
    add_action, request, values, ChoicePage, Effect, FormPage, FormTarget, Page, SettingValue,
    SettingsCatalog, SettingsCollection, ADD, SAVE,
};
use hanafubuki_agent_settings_types::{SettingChange, SettingWriteOp, SettingsWrite};

impl FormPage {
    pub(super) fn review(&self, catalog: &SettingsCatalog, subject: &str, action: &str) -> String {
        if action == "issue" {
            return format!("{subject} · The previous inbound key stops working. Copy the new key before closing.");
        }
        if !matches!(action, ADD | SAVE) {
            return subject.into();
        }
        let mut review = vec![subject.to_string()];
        for spec in self.fields(catalog) {
            if !values::holds(spec.visible_if.as_ref(), |key| self.value(catalog, key)) {
                continue;
            }
            let value = self.value(catalog, &spec.key);
            if self.drafts.contains_key(&spec.key)
                || matches!(&value, Some(SettingValue::Boolean(true)))
                || matches!(
                    spec.key.as_str(),
                    "nodeId" | "localNode" | "sharedThreads" | "createWorkspaces"
                )
            {
                review.push(format!(
                    "{}: {}",
                    spec.label,
                    values::value_text(spec, value.as_ref(), false)
                ));
            }
        }
        review.join(" · ")
    }

    /// The draft saved: added, or written together.
    pub(super) fn submit(
        &self,
        catalog: &SettingsCatalog,
        collection: Option<&SettingsCollection>,
    ) -> Effect {
        match (&self.target, collection) {
            (FormTarget::Add { .. }, Some(collection)) => {
                let named = add_action(Some(collection))
                    .is_some_and(|action| action.names_record.is_some());
                let mut request = request(collection, named.then_some(self.name.as_str()), ADD);
                request.values = self.drafts.clone();
                if let Some(action) = add_action(Some(collection)).filter(|a| a.confirm) {
                    return Effect::Push(Box::new(Page::Choice(ChoicePage::confirm(
                        &action.label,
                        &self.review(catalog, &collection.title, ADD),
                        request,
                    ))));
                }
                Effect::Run {
                    request,
                    pop: false,
                }
            }
            (FormTarget::Group { .. }, _) if !self.drafts.is_empty() => {
                Effect::Write(SettingsWrite {
                    changes: self
                        .drafts
                        .iter()
                        .map(|(key, value)| SettingChange {
                            key: key.clone(),
                            op: SettingWriteOp::Set(value.clone()),
                        })
                        .collect(),
                })
            }
            _ => Effect::Pop,
        }
    }
}

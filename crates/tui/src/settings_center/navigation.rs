// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The settings page stack as clickable breadcrumbs, and what a write or
//! an action answered: the notice under the breadcrumbs, and the page that
//! comes back to the row that opened it.

use std::time::Instant;

use hanafubuki_agent_client_types::SettingsCatalog;
use hanafubuki_agent_foundation::settings::SettingApply;
use hanafubuki_agent_settings_types::SettingsWriteOutcome;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::form::FormTarget;
use super::{
    collection, values, Attach, CenterRequest, Notice, Page, PageOverride, Pending, SettingsCenter,
};
use crate::agent_bridge::CatalogOutcome;

impl SettingsCenter {
    /// What a call answered: a field saved, a record added or an action
    /// run, and what it said.
    pub(super) fn done(&mut self, pending: Pending, outcome: CatalogOutcome) {
        match (pending, outcome) {
            (Pending::Read, _) => {}
            (Pending::Edit(at), outcome) => {
                self.notice = Notice::done(match &outcome {
                    CatalogOutcome::Written(written) => saved_notice(written),
                    _ => "Saved".to_string(),
                });
                match self.pages.get_mut(at) {
                    Some(Page::Main(page)) => page.saved(),
                    // A commit group saved together is done.
                    Some(Page::Form(page)) if matches!(page.target, FormTarget::Group { .. }) => {
                        self.pages.truncate(at)
                    }
                    Some(Page::Form(page)) => page.saved(),
                    _ => {}
                }
            }
            (
                Pending::Action {
                    at,
                    collection,
                    action,
                },
                CatalogOutcome::Acted(acted),
            ) => {
                let mut message = acted.message.clone();
                if let Some(key) = acted.issued_credential.clone() {
                    self.pages
                        .push(Page::Choice(super::choice::ChoicePage::inspect(
                            "Inbound pairing key",
                            key,
                            true,
                        )));
                } else if matches!(collection.as_str(), "threadNodes" | "threadPeers") {
                    if let Some(value) = message.take() {
                        self.pages
                            .push(Page::Choice(super::choice::ChoicePage::inspect(
                                "Thread connection",
                                value,
                                false,
                            )));
                    }
                }
                // A record added in its form returns to the collection; one
                // added by a page of its own returns there when that page's
                // views end.
                if let Some(Page::Form(form)) = self.pages.get_mut(at) {
                    if action == "save" {
                        form.saved();
                    }
                    if matches!(form.target, FormTarget::Add { .. })
                        || (action == "save" && acted.record.is_some())
                    {
                        self.pages.truncate(at);
                    }
                }
                if let Some(record) = acted.record.as_deref() {
                    let catalog = self.catalog.as_ref();
                    let found = self.pages.iter().position(
                        |page| matches!(page, Page::Collection(page) if page.id() == collection),
                    );
                    if let Some(Page::Collection(page)) =
                        found.and_then(|at| self.pages.get_mut(at))
                    {
                        page.select_record(catalog, record);
                    }
                }
                self.notice = Notice::done(match message {
                    Some(message) => message,
                    None => match action.as_str() {
                        "save" => "Saved".to_string(),
                        "add" => "Added".to_string(),
                        "delete" => "Deleted".to_string(),
                        _ => format!("Done: {action}"),
                    },
                });
            }
            (Pending::Action { .. }, _) => {}
        }
    }

    /// Why a call failed: in the field that was edited, and under the
    /// breadcrumbs.
    pub(super) fn failed(&mut self, pending: Pending, error: String) {
        match pending {
            Pending::Read => {}
            Pending::Edit(at) => match self.pages.get_mut(at) {
                Some(Page::Main(page)) => page.refused(&error),
                Some(Page::Form(page)) => page.refused(&error),
                _ => {}
            },
            Pending::Action { .. } => {}
        }
        self.notice = Notice::Failed(format!("Could not save: {error}"));
    }

    pub(crate) fn notice_deadline(&self) -> Option<Instant> {
        match self.notice {
            Notice::Done(_, deadline) => Some(deadline),
            _ => None,
        }
    }

    pub(super) fn expire_notice(&mut self, now: Instant) {
        if self
            .notice_deadline()
            .is_some_and(|deadline| now >= deadline)
        {
            self.notice = Notice::Ready;
        }
    }

    pub(super) fn return_to(&mut self, index: usize) {
        for page in self.pages.iter().skip(index + 1).rev() {
            if let Page::Hosted { command, .. } = page {
                self.requests.push(CenterRequest::ClosePage(command));
            }
        }
        self.pages.truncate(index + 1);
        self.layout = Default::default();
    }

    /// The page the command's view shows within its own, as the view says
    /// as it is drawn; `None` when it is the command's page itself.
    pub(crate) fn show_hosted_subpage(&mut self, subpage: Option<&str>) {
        if let Some(Page::Hosted { subpage: shown, .. }) = self.pages.last_mut() {
            *shown = subpage.map(str::to_string);
        }
    }

    pub(super) fn render_breadcrumbs(
        &self,
        catalog: &SettingsCatalog,
        area: Rect,
        buf: &mut Buffer,
    ) -> (Vec<(Rect, usize)>, u16) {
        let titles = self
            .pages
            .iter()
            .flat_map(|page| match page {
                Page::Main(_) => vec!["Settings".to_string()],
                Page::Collection(page) => vec![page.title(catalog)],
                Page::Form(page) => vec![page.title(catalog)],
                Page::Choice(page) => vec![page.title.clone()],
                Page::Tool(_) => vec!["Choose a tool".into()],
                Page::Role(_) => vec!["Choose a role".into()],
                Page::Server(_) => vec!["Choose from the server".into()],
                Page::List(page) => vec![page.spec.label.clone()],
                Page::Hosted { title, subpage, .. } => [Some(title.clone()), subpage.clone()]
                    .into_iter()
                    .flatten()
                    .collect(),
            })
            .collect::<Vec<_>>();
        crate::breadcrumb::paint(area, buf, &titles)
    }
}

pub(super) fn hosted_title(page: &PageOverride, catalog: &SettingsCatalog) -> String {
    match &page.attach {
        Attach::Row { label, .. } | Attach::Record { label, .. } => (*label).to_string(),
        Attach::Setting(key) => catalog
            .sections
            .iter()
            .flat_map(|section| &section.settings)
            .find(|setting| setting.key == *key)
            .map(|setting| setting.label.clone())
            .unwrap_or_else(|| page.id.to_string()),
        Attach::Add { collection } => catalog
            .collections
            .iter()
            .find(|candidate| candidate.id == *collection)
            .and_then(|collection| {
                collection
                    .actions
                    .iter()
                    .find(|action| action.id == collection::ADD)
            })
            .map(|action| action.label.clone())
            .unwrap_or_else(|| page.id.to_string()),
        Attach::RecordField {
            collection, field, ..
        } => catalog
            .collections
            .iter()
            .find(|candidate| candidate.id == *collection)
            .and_then(|collection| {
                collection
                    .record
                    .iter()
                    .find(|setting| setting.key == *field)
            })
            .map(|setting| setting.label.clone())
            .unwrap_or_else(|| page.id.to_string()),
    }
}

/// What a write said: saved, and whether a layer above the user's file
/// keeps another value, or when it applies.
fn saved_notice(written: &SettingsWriteOutcome) -> String {
    let mut notice = "Saved".to_string();
    if let Some(source) = written
        .shadowed
        .iter()
        .find_map(|(_, source)| values::source_text(source))
    {
        notice.push_str(&format!(" · the {source} layer overrides it"));
    }
    let apply = written.apply.iter().map(|(_, apply)| *apply);
    if apply.clone().any(|apply| apply == SettingApply::NextLaunch) {
        notice.push_str(" · applies at next launch");
    } else if apply
        .into_iter()
        .any(|apply| apply == SettingApply::NextSession)
    {
        notice.push_str(" · applies from the next session");
    }
    notice
}

// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/config`'s settings center (Codex's `config_panel/`, full screen): the
//! facade's settings catalog as tabs of label · value · description rows,
//! with no code of its own per setting.
//!
//! The center is a stack of pages over the catalog: the tabs (`main`), a
//! collection's records (`collection`), a record or a commit group as a
//! form (`form`), a choice, a list of texts or a confirmation (`editor`),
//! and a command's views shown as a page (`registry`). A page's keys turn
//! into an [`Effect`]; what it asks of the Agent is a [`CenterRequest`]
//! the app runs off its loop, one at a time, and the answer
//! ([`CatalogReply`]) brings the catalog read again after it. Nothing here
//! waits for the Agent.

mod choice;
mod collection;
mod editor;
mod form;
mod hints;
mod main_page;
mod mouse;
mod navigation;
mod registry;
mod render;
mod role_picker;
mod server_picker;
#[cfg(test)]
mod tests;
mod tool_picker;
mod values;

use hanafubuki_agent_client_types::{SettingsActionRequest, SettingsCatalog};
use hanafubuki_agent_foundation::settings::SettingValue;
use hanafubuki_agent_settings_types::{SettingChange, SettingWriteOp, SettingsWrite};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use serde_json::Value;
use std::time::{Duration, Instant};

use crate::agent_bridge::{CatalogCall, CatalogReply};
use choice::ChoicePage;
use collection::CollectionPage;
use editor::{ListPage, ListState};
use form::FormPage;
use main_page::MainPage;
pub(crate) use mouse::MouseRoute;
pub(crate) use registry::{Attach, PageOverride};
use render::Layout;

/// What the app does for the center.
#[derive(Debug)]
pub(crate) enum CenterRequest {
    CopyValue,
    Extension(std::sync::Arc<crate::commands::Choice>),
    Reveal(hanafubuki_agent_app_server_protocol::settings::SecretField),
    /// Runs the call off the loop; its reply comes back to
    /// [`SettingsCenter::on_reply`].
    Call(u64, CatalogCall),
    /// Shows the views of the page now on top, on its record.
    OpenPage(&'static PageOverride, Option<String>),
    OpenModel(String, crate::commands::providers::ModelSetting),
    /// Asks the named server what it offers for a record's Provider
    /// (`provider` `None`) or model (`Some(provider)`); the answer comes
    /// back as a [`WorkspaceEvent::ServerOptions`].
    AskServer {
        server: String,
        provider: Option<String>,
    },
    ClosePage(&'static str),
    Close,
}

pub(crate) struct SettingsCenter {
    catalog: Option<SettingsCatalog>,
    /// Why the catalog could not be read, while none was.
    read_error: Option<String>,
    /// The tabs at the bottom, the open page on top.
    pages: Vec<Page>,
    notice: Notice,
    /// The call the Agent is answering, and the page it was made from.
    pending: Option<(u64, Pending)>,
    /// A refresh arrived while a call was pending: read the catalog once
    /// when that call is answered.
    refresh_dirty: bool,
    next_request: u64,
    /// The latest call whose answer came.
    answered: u64,
    requests: Vec<CenterRequest>,
    /// The number of the latest check of a page that is a command's views.
    page_checks: u64,
    /// What `/config` named, opened once the catalog is read, and the
    /// record a record's page is opened on.
    target: Option<(String, Option<String>)>,
    /// Where the last frame put the tabs and the rows, for the pointer.
    layout: Layout,
    press: crate::interaction::Press<mouse::Target>,
}

/// One page of the stack.
enum Page {
    Main(MainPage),
    Collection(CollectionPage),
    Form(FormPage),
    Choice(ChoicePage),
    List(ListPage),
    Tool(tool_picker::ToolPicker),
    Role(role_picker::RolePicker),
    Server(server_picker::ServerPicker),
    /// A command's views ([`registry`]).
    Hosted {
        command: &'static str,
        title: String,
        /// The page the view shows within the command's, when it has more
        /// than one: a last breadcrumb, which Esc leaves.
        subpage: Option<String>,
    },
}

impl Page {
    fn list_mut(&mut self) -> Option<&mut ListState> {
        match self {
            Page::Main(page) => Some(&mut page.list),
            Page::Collection(page) => Some(&mut page.list),
            Page::Form(page) => Some(&mut page.list),
            Page::Choice(page) => Some(&mut page.list),
            Page::Tool(page) => Some(&mut page.list),
            Page::Role(page) => Some(&mut page.list),
            Page::Server(page) => Some(&mut page.list),
            Page::List(page) => Some(&mut page.list),
            Page::Hosted { .. } => None,
        }
    }
}

/// What a page asks for after a key.
enum Effect {
    Error(String),
    CopyValue,
    Extension(std::sync::Arc<crate::commands::Choice>),
    Reveal(hanafubuki_agent_app_server_protocol::settings::SecretField),
    None,
    Push(Box<Page>),
    Pop,
    Close,
    /// A page, on a record when it is a record's.
    Open(&'static PageOverride, Option<String>),
    OpenModel {
        provider: String,
        setting: crate::commands::providers::ModelSetting,
    },
    /// A field of the page `at` (the page itself when `None`) takes `value`;
    /// `pop` closes the page that chose it.
    Edit {
        key: String,
        value: Value,
        at: Option<usize>,
        pop: bool,
    },
    /// The page that chose closes, and the selected field of the page at
    /// this index is typed in its row (a choice-or-text's Custom).
    Type(usize),
    /// The setting `key` is removed from the user's file.
    Reset(String),
    /// Writes settings together (a commit group).
    Write(SettingsWrite),
    /// Runs an action of a collection; `pop` closes the confirmation.
    Run {
        request: SettingsActionRequest,
        pop: bool,
    },
}

/// What a call answers for.
enum Pending {
    Read,
    /// A change of a field of the page at this index.
    Edit(usize),
    /// An action of the collection run from the page at this index.
    Action {
        at: usize,
        collection: String,
        action: String,
    },
}

/// The line under the title.
enum Notice {
    Ready,
    /// What runs: `Saving…` for an edit, an action's label (`List
    /// models…`).
    Busy(String),
    Done(String, Instant),
    Failed(String),
}

impl Notice {
    fn done(text: String) -> Self {
        Self::Done(text, Instant::now() + Duration::from_secs(3))
    }
}

impl SettingsCenter {
    /// The center reading the catalog, opening `target` (a tab, a section,
    /// a collection or a page; a record's page on `record`) once it is read.
    pub(crate) fn new(target: Option<String>, record: Option<String>) -> Self {
        let mut center = Self {
            catalog: None,
            read_error: None,
            pages: vec![Page::Main(MainPage::default())],
            notice: Notice::Ready,
            pending: None,
            refresh_dirty: false,
            next_request: 0,
            answered: 0,
            requests: Vec::new(),
            page_checks: 0,
            target: target.map(|target| (target, record)),
            layout: Layout::default(),
            press: crate::interaction::Press::default(),
        };
        center.call(Pending::Read, CatalogCall::Read);
        center
    }

    /// What the app is to do, since it last asked.
    pub(crate) fn take_requests(&mut self) -> Vec<CenterRequest> {
        std::mem::take(&mut self.requests)
    }

    /// Reads the catalog again, as another connection changed the settings:
    /// the rows show what the server now has. While a call is pending only a
    /// dirty flag is set; its answer issues one final read.
    pub(crate) fn refresh(&mut self) {
        if self.pending.is_none() {
            self.call(Pending::Read, CatalogCall::Read);
        } else {
            self.refresh_dirty = true;
        }
    }

    /// The command whose views the page on top is.
    pub(crate) fn hosted_command(&self) -> Option<&'static str> {
        match self.pages.last() {
            Some(Page::Hosted { command, .. }) => Some(command),
            _ => None,
        }
    }

    /// The number of a new check of the page that is a command's views.
    pub(crate) fn next_page_check(&mut self) -> u64 {
        self.page_checks += 1;
        self.page_checks
    }

    /// Whether `check` is the latest: an earlier one was sent before a
    /// key whose step has not shown its view yet.
    pub(crate) fn is_latest_page_check(&self, check: u64) -> bool {
        check == self.page_checks
    }

    /// What a page that is a command's views saved itself (the keymap,
    /// the presets, the theme), said under the title as the center's own
    /// writes are: the transcript it also goes into is hidden while the
    /// center is open.
    pub(crate) fn report(&mut self, outcome: Result<String, String>) {
        self.notice = match outcome {
            Ok(message) => Notice::done(message),
            Err(error) => Notice::Failed(error),
        };
    }

    /// The command's views closed: back to the row that opened them, and
    /// the values they may have saved read again.
    pub(crate) fn hosted_closed(&mut self) {
        if matches!(self.pages.last(), Some(Page::Hosted { .. })) {
            self.pages.pop();
            if self.pending.is_none() {
                self.call(Pending::Read, CatalogCall::Read);
            }
        }
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        self.press.cancel();
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.requests.push(CenterRequest::Close);
            return;
        }
        let Some(catalog) = self.catalog.as_ref() else {
            if key.code == KeyCode::Esc {
                self.requests.push(CenterRequest::Close);
            }
            return;
        };
        let top = self.pages.len() - 1;
        let items = self.list_items(top);
        let effect = match &mut self.pages[top] {
            Page::Main(page) => page.handle_key(key, catalog),
            Page::Collection(page) => page.handle_key(key, catalog),
            Page::Form(page) => page.handle_key(key, catalog, top),
            Page::Choice(page) => page.handle_key(key),
            Page::Tool(page) => page.handle_key(key, &items),
            Page::Role(page) => page.handle_key(key),
            Page::Server(page) => page.handle_key(key),
            Page::List(page) => page.handle_key_with(key, &items),
            Page::Hosted { .. } => Effect::None,
        };
        self.apply(effect);
    }

    /// Pasted text, into the field being edited.
    pub(crate) fn handle_paste(&mut self, text: &str) {
        self.press.cancel();
        match self.pages.last_mut() {
            Some(Page::Main(page)) => page.paste(text),
            Some(Page::Form(page)) => page.paste(text),
            Some(Page::Tool(page)) => page.paste(text),
            Some(Page::Role(page)) => page.paste(text),
            Some(Page::Server(page)) => page.paste(text),
            Some(Page::List(page)) => page.paste(text),
            _ => {}
        }
    }

    /// The answer to a call: the catalog read after it, and what the call
    /// did said under the title.
    pub(crate) fn on_reply(&mut self, reply: CatalogReply) {
        // A read answered after a later call's answer is older than it.
        self.press.cancel();
        self.layout = Layout::default();
        let newest = reply.request > self.answered;
        self.answered = self.answered.max(reply.request);
        match reply.catalog {
            Ok(catalog) if newest => {
                if self.catalog.is_none() {
                    if let Some(Page::Main(page)) = self.pages.first_mut() {
                        page.show_tab(&catalog, 0);
                    }
                }
                self.catalog = Some(catalog);
                self.read_error = None;
            }
            Ok(_) => {}
            Err(error) if self.catalog.is_none() => self.read_error = Some(error),
            Err(error) => {
                self.notice = Notice::Failed(format!("The settings were not read again: {error}"))
            }
        }
        let pending = match &self.pending {
            Some((id, _)) if *id == reply.request => {
                self.pending.take().map(|(_, pending)| pending)
            }
            _ => None,
        };
        if let Some(pending) = pending {
            match reply.outcome {
                Ok(outcome) => self.done(pending, outcome),
                Err(error) => self.failed(pending, error),
            }
        }
        self.prune();
        if self.catalog.is_some() {
            if let Some((target, record)) = self.target.take() {
                self.open_target(&target, record);
            }
        }
        if self.pending.is_none() && self.refresh_dirty {
            self.refresh_dirty = false;
            self.call(Pending::Read, CatalogCall::Read);
        }
    }

    pub(crate) fn revealed(&mut self, value: Result<Option<String>, String>) {
        let editor = match self.pages.last_mut() {
            Some(Page::Main(page)) => page.editor.as_mut(),
            Some(Page::Form(page)) => page.editor.as_mut(),
            _ => None,
        };
        if let Some(editor) = editor {
            match value {
                Ok(text) => editor.show_secret(text.as_deref().unwrap_or_default()),
                Err(e) => editor.error = Some(e),
            }
        }
    }

    /// What a named server answered for the picker showing that server's
    /// Providers, or one Provider's models: the open page takes it when it
    /// is the one that asked.
    pub(crate) fn server_options(
        &mut self,
        options: crate::agent_bridge::remote_servers::ServerOptions,
    ) {
        if let Some(Page::Server(picker)) = self.pages.last_mut() {
            picker.answered(options);
        }
    }

    pub(crate) fn inspected(&self) -> Option<&str> {
        match self.pages.last()? {
            Page::Choice(choice) => choice.inspected(),
            _ => None,
        }
    }

    fn apply(&mut self, effect: Effect) {
        match effect {
            Effect::Error(error) => self.notice = Notice::Failed(error),
            Effect::CopyValue => self.requests.push(CenterRequest::CopyValue),
            Effect::Reveal(field) => self.requests.push(CenterRequest::Reveal(field)),
            Effect::None => {}
            Effect::Push(page) => {
                if let Page::Server(picker) = page.as_ref() {
                    self.requests.push(CenterRequest::AskServer {
                        server: picker.server().to_string(),
                        provider: picker.provider().map(str::to_string),
                    });
                }
                self.pages.push(*page);
            }
            Effect::Pop => {
                if self.pages.len() > 1 {
                    self.pages.pop();
                }
            }
            Effect::Close => self.requests.push(CenterRequest::Close),
            Effect::Extension(choice) => self.requests.push(CenterRequest::Extension(choice)),
            Effect::Open(page, record) => self.open_page(page, record),
            Effect::OpenModel { provider, setting } => {
                self.pages.push(Page::Hosted {
                    command: crate::commands::providers::PROVIDERS.name,
                    title: setting.label.clone(),
                    subpage: None,
                });
                self.requests
                    .push(CenterRequest::OpenModel(provider, setting));
            }
            Effect::Edit {
                key,
                value,
                at,
                pop,
            } => {
                let at = at.unwrap_or(self.pages.len() - 1);
                if pop {
                    self.pages.pop();
                }
                self.edit(at, key, value);
            }
            Effect::Type(at) => {
                self.pages.pop();
                let Some(catalog) = self.catalog.as_ref() else {
                    return;
                };
                match self.pages.get_mut(at) {
                    Some(Page::Main(page)) => page.type_selected(catalog),
                    Some(Page::Form(page)) => page.type_selected(catalog),
                    _ => {}
                }
            }
            Effect::Reset(key) => self.write(
                0,
                SettingsWrite {
                    changes: vec![SettingChange {
                        key,
                        op: SettingWriteOp::Reset,
                    }],
                },
            ),
            Effect::Write(write) => self.write(self.pages.len() - 1, write),
            Effect::Run { request, pop } => {
                if pop {
                    self.pages.pop();
                }
                let at = self.pages.len() - 1;
                let action = request.action.clone();
                let collection = request.collection.clone();
                self.send(
                    Pending::Action {
                        at,
                        collection,
                        action,
                    },
                    CatalogCall::Action(request),
                );
            }
        }
    }

    /// The field `key` of the page at `at` takes `value`: a setting is
    /// written at once, a record's field saved with what it holds unsaved,
    /// a form that is a draft keeps it.
    pub(crate) fn edit(&mut self, at: usize, key: String, value: Value) {
        let catalog = self.catalog.as_ref();
        match self.pages.get_mut(at) {
            Some(Page::Main(page)) => {
                if key == "network.proxyMode"
                    && value == "manual"
                    && catalog.is_some_and(|c| page.request_manual_address(c))
                {
                    return;
                }
                self.write(
                    at,
                    SettingsWrite {
                        changes: vec![SettingChange {
                            key,
                            op: SettingWriteOp::Set(value),
                        }],
                    },
                )
            }
            Some(Page::Form(form)) => {
                form.set_draft(key, value);
                match catalog.and_then(|catalog| form.live_save(catalog)) {
                    Some(request) => self.send(Pending::Edit(at), CatalogCall::Action(request)),
                    None => form.editor = None,
                }
            }
            _ => {}
        }
    }

    fn write(&mut self, at: usize, write: SettingsWrite) {
        self.send(Pending::Edit(at), CatalogCall::Write(write));
    }

    /// Sends a change, unless one is still being saved.
    fn send(&mut self, pending: Pending, call: CatalogCall) {
        if matches!(
            self.pending,
            Some((_, Pending::Edit(_) | Pending::Action { .. }))
        ) {
            self.notice = Notice::Failed("Wait for the last change to be saved.".to_string());
            return;
        }
        self.notice = Notice::Busy(match (&pending, &call) {
            (Pending::Action { .. }, CatalogCall::Action(request)) => {
                collection::running(self.catalog.as_ref(), request)
            }
            _ => "Saving…".to_string(),
        });
        self.call(pending, call);
    }

    fn call(&mut self, pending: Pending, call: CatalogCall) {
        self.next_request += 1;
        self.pending = Some((self.next_request, pending));
        self.requests
            .push(CenterRequest::Call(self.next_request, call));
    }

    /// The pages whose record or collection the catalog no longer has (a
    /// record deleted) are closed.
    fn prune(&mut self) {
        let Some(catalog) = self.catalog.as_ref() else {
            return;
        };
        let gone = self.pages.iter().position(|page| match page {
            Page::Collection(page) => page.collection(catalog).is_none(),
            Page::Form(page) => !page.exists(catalog),
            _ => false,
        });
        if let Some(gone) = gone {
            self.pages.truncate(gone.max(1));
        }
    }

    fn open_page(&mut self, page: &'static PageOverride, record: Option<String>) {
        let Some(catalog) = &self.catalog else { return };
        self.pages.push(Page::Hosted {
            command: page.command.name,
            title: navigation::hosted_title(page, catalog),
            subpage: None,
        });
        self.requests.push(CenterRequest::OpenPage(page, record));
    }

    /// Runs the action of a collection a page asked for (a Provider's
    /// model chosen), at the revision the center read, as its own.
    pub(crate) fn run_action(
        &mut self,
        collection: &str,
        record: Option<&str>,
        action: &str,
        values: serde_json::Map<String, Value>,
    ) {
        let Some(found) = self.catalog.as_ref().and_then(|catalog| {
            catalog
                .collections
                .iter()
                .find(|candidate| candidate.id == collection)
        }) else {
            return;
        };
        let mut request = collection::request(found, record, action);
        request.values = values;
        let at = self.pages.len() - 1;
        let collection = request.collection.clone();
        self.send(
            Pending::Action {
                at,
                collection,
                action: action.to_string(),
            },
            CatalogCall::Action(request),
        );
    }

    /// `/config TARGET`: a tab, a section, a collection or a page; a
    /// record's page opens over its record's form.
    fn open_target(&mut self, target: &str, record: Option<String>) {
        let Some(catalog) = self.catalog.as_ref() else {
            return;
        };
        // A page that adds to a collection opens over it.
        if let Some(page) = registry::page(target) {
            if let Attach::Add { collection } = page.attach {
                self.open_target(collection, None);
                if matches!(self.pages.last(), Some(Page::Collection(_))) {
                    self.open_page(page, None);
                }
                return;
            }
        }
        let Some(Page::Main(main)) = self.pages.first_mut() else {
            return;
        };
        let page = registry::page(target);
        let effect = match page.map(|page| &page.attach) {
            Some(Attach::Record { collection, .. }) => main.open_target(catalog, collection),
            _ => main.open_target(catalog, target),
        };
        let Some(effect) = effect else {
            self.notice = Notice::Failed(format!(
                "There is no settings page `{target}`: a tab, a section, a collection or a page names one."
            ));
            return;
        };
        self.apply(effect);
        let (Some(page), Some(record)) = (page, record) else {
            return;
        };
        let Some(Page::Collection(list)) = self.pages.last_mut() else {
            return;
        };
        let catalog = self.catalog.as_ref();
        list.select_record(catalog, &record);
        let form = catalog
            .and_then(|catalog| list.collection(catalog))
            .and_then(|collection| {
                let stored = collection
                    .records
                    .iter()
                    .find(|stored| stored.id == record)?;
                Some(FormPage::record(collection, stored))
            });
        match form {
            Some(form) => {
                self.pages.push(Page::Form(form));
                self.open_page(page, Some(record));
            }
            None => {
                self.notice = Notice::Failed(format!("There is no `{record}` to open."));
            }
        }
    }

    /// Whether a field is being edited in the page on top.
    fn editing(&self) -> bool {
        match self.pages.last() {
            Some(Page::Main(page)) => {
                page.editor.is_some() || page.search.as_ref().is_some_and(|search| search.editing)
            }
            Some(Page::Form(page)) => page.editor.is_some(),
            Some(Page::Tool(page)) => page.editor.is_some(),
            Some(Page::Role(_)) => false,
            Some(Page::Server(_)) => false,
            Some(Page::List(page)) => page.editor.is_some(),
            _ => false,
        }
    }

    /// The items of the list the page `at` edits, as its field holds them.
    fn list_items(&self, at: usize) -> Vec<String> {
        let value = match self.pages.get(at) {
            Some(Page::Tool(page)) => self.field_value(page.at, &page.key),
            Some(Page::List(list)) => self.field_value(list.at, &list.spec.key),
            _ => None,
        };
        match value {
            Some(SettingValue::TextList(items)) => items,
            Some(SettingValue::Text(matcher)) => vec![matcher],
            _ => Vec::new(),
        }
    }

    /// The value of the field `key` of the page at `at`, as it is shown.
    fn field_value(&self, at: usize, key: &str) -> Option<SettingValue> {
        let catalog = self.catalog.as_ref()?;
        match self.pages.get(at)? {
            Page::Main(_) => main_page::setting_value(catalog, key).cloned(),
            Page::Form(form) => form.value(catalog, key),
            _ => None,
        }
    }
}

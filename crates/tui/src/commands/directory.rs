use super::{PageOverride, BUILTINS};
use hanafubuki_agent_app_server_protocol::extensions::{
    ActionCatalog, ActionDescriptor, ActionInput, ActionPlacement,
};
use hanafubuki_agent_ui_host::{Command, CommandHandle, Intent, PluginDef, UiHost};
use std::{cell::RefCell, fmt, sync::Arc};

pub(crate) struct Choice {
    pub name: String,
    pub aliases: Vec<String>,
    pub description: String,
    pub inline_args: bool,
    pub target: Target,
}

pub(crate) enum Target {
    Builtin,
    Native(CommandHandle),
    Server(ActionDescriptor, u64),
}
impl Choice {
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str))
    }
}
impl fmt::Debug for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}
impl PartialEq for Choice {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

use hanafubuki_agent_ui_host::BUILTIN_OWNER;

pub(crate) fn builtin_plugin() -> PluginDef {
    let commands = BUILTINS
        .iter()
        .map(|(spec, pages)| {
            let name = spec.name;
            Command {
                name: name.into(),
                aliases: spec.aliases.iter().map(|s| s.to_string()).collect(),
                description: spec.description.into(),
                inline_args: spec.inline_args,
                settings_pages: pages.iter().map(|p| p.id.into()).collect(),
                execute: Arc::new(move |_| Ok(Intent::Builtin(name.into()))),
            }
        })
        .collect();
    hanafubuki_agent_ui_host::ui_plugin(BUILTIN_OWNER, commands)
}

struct Directory {
    host: Option<Arc<UiHost>>,
    native: Vec<Arc<Choice>>,
    peer: Vec<Arc<Choice>>,
    peer_revision: Option<u64>,
    commands: Arc<Vec<Arc<Choice>>>,
    sidebar: Arc<Vec<Arc<Choice>>>,
    status: std::collections::BTreeMap<
        String,
        (
            String,
            hanafubuki_agent_app_server_protocol::extensions::StatusField,
        ),
    >,
    status_pages: Vec<hanafubuki_agent_app_server_protocol::extensions::ReportPage>,
    hidden: Vec<String>,
    pages: Vec<&'static PageOverride>,
}

impl Directory {
    fn new() -> Self {
        let mut dir = Self {
            host: None,
            native: Vec::new(),
            peer: Vec::new(),
            peer_revision: Some(0),
            commands: Arc::default(),
            sidebar: Arc::default(),
            status: Default::default(),
            status_pages: vec![],
            hidden: Vec::new(),
            pages: Vec::new(),
        };
        // Widgets can be driven on their own, before a terminal host starts.
        for &(spec, pages) in BUILTINS {
            dir.native.push(Arc::new(Choice {
                name: spec.name.into(),
                aliases: spec.aliases.iter().map(|s| s.to_string()).collect(),
                description: spec.description.into(),
                inline_args: spec.inline_args,
                target: Target::Builtin,
            }));
            dir.pages.extend_from_slice(pages);
        }
        dir.merge();
        dir
    }
    fn merge(&mut self) {
        let visible = |choice: &&Arc<Choice>| {
            matches!(choice.target, Target::Builtin) || !self.hidden.contains(&choice.name)
        };
        let entries = self.native.iter().chain(&self.peer).filter(visible);
        self.commands = Arc::new(
            entries
                .clone()
                .filter(|c| match &c.target {
                    Target::Server(a, _) => a.placements.contains(&ActionPlacement::Slash),
                    _ => true,
                })
                .cloned()
                .collect(),
        );
        self.status.clear();
        self.status_pages.clear();
        for entry in entries.clone() {
            if let Target::Server(action, _) = &entry.target {
                if let Some(field) = action.status_field {
                    self.status
                        .insert(entry.name.clone(), (action.title.clone(), field));
                }
                self.status_pages.extend_from_slice(&action.status_pages);
            }
        }
        self.sidebar = Arc::new(entries.filter(|c| matches!(&c.target, Target::Server(a, _) if a.placements.contains(&ActionPlacement::Sidebar))).cloned().collect());
    }
    fn refresh(&mut self) {
        let Some(host) = &self.host else { return };
        self.native.clear();
        self.pages.clear();
        let mut handles = host.commands();
        handles.sort_by_key(|h| {
            if h.owner() == BUILTIN_OWNER {
                (0, String::new())
            } else {
                (1, format!("{}:{}", h.owner(), h.spec().name))
            }
        });
        for handle in handles {
            let spec = handle.spec();
            let builtin = handle.owner() == BUILTIN_OWNER;
            if builtin {
                self.pages.extend(
                    BUILTINS
                        .iter()
                        .flat_map(|(_, pages)| pages.iter().copied())
                        .filter(|page| spec.settings_pages.iter().any(|id| id == page.id)),
                );
            }
            self.native.push(Arc::new(Choice {
                name: spec.name.clone(),
                aliases: spec.aliases.clone(),
                description: spec.description.clone(),
                inline_args: spec.inline_args,
                target: if builtin {
                    Target::Builtin
                } else {
                    Target::Native(handle)
                },
            }));
        }
        self.merge();
    }
}

// Ratatui owns these snapshots on the terminal thread. Kardia workers only
// enqueue invalidations. Each run installs and restores its own directory.
thread_local! { static DIRECTORY: RefCell<Directory> = RefCell::new(Directory::new()); }

pub(crate) struct Installed(Option<Directory>);
impl Drop for Installed {
    fn drop(&mut self) {
        if let Some(old) = self.0.take() {
            DIRECTORY.with(|d| d.replace(old));
        }
    }
}
pub(crate) fn install(host: Arc<UiHost>) -> Installed {
    let mut dir = Directory::new();
    dir.host = Some(host);
    dir.refresh();
    Installed(Some(DIRECTORY.with(|d| d.replace(dir))))
}
pub(crate) fn refresh() {
    DIRECTORY.with_borrow_mut(Directory::refresh);
}
pub(crate) fn reset_peer(connected: bool) {
    DIRECTORY.with_borrow_mut(|d| {
        d.peer_revision = connected.then_some(0);
        d.peer.clear();
        d.merge();
    });
}
pub(crate) fn replace_peer(catalog: ActionCatalog) {
    DIRECTORY.with_borrow_mut(|d| {
        if d.peer_revision.is_none_or(|rev| rev > catalog.revision) {
            return;
        }
        d.peer_revision = Some(catalog.revision);
        d.peer = catalog
            .actions
            .into_iter()
            .map(|action| {
                Arc::new(Choice {
                    name: format!("{}:{}", action.id.owner, action.id.local_id),
                    aliases: vec![],
                    inline_args: action.input == ActionInput::Text,
                    description: action.title.clone(),
                    target: Target::Server(action, catalog.revision),
                })
            })
            .collect();
        d.merge();
    });
}
pub(crate) fn set_hidden(hidden: &[String]) -> bool {
    DIRECTORY.with_borrow_mut(|d| {
        if d.hidden == hidden {
            return false;
        }
        d.hidden = hidden.to_vec();
        d.merge();
        true
    })
}
pub(crate) fn sidebar() -> Arc<Vec<Arc<Choice>>> {
    DIRECTORY.with_borrow(|d| d.sidebar.clone())
}
pub(crate) fn components() -> Vec<Arc<Choice>> {
    DIRECTORY.with_borrow(|d| {
        d.native
            .iter()
            .chain(&d.peer)
            .filter(|c| match &c.target {
                Target::Builtin => false,
                Target::Native(handle) => !handle.spec().settings_pages.is_empty(),
                Target::Server(action, _) => {
                    !action.placements.is_empty() || action.status_field.is_some()
                }
            })
            .filter(|c| !d.hidden.contains(&c.name))
            .cloned()
            .collect()
    })
}
pub(crate) fn lookup(name: &str) -> Option<Arc<Choice>> {
    DIRECTORY.with_borrow(|d| {
        d.native
            .iter()
            .chain(&d.peer)
            .filter(|c| matches!(c.target, Target::Builtin) || !d.hidden.contains(&c.name))
            .find(|c| c.name == name)
            .cloned()
    })
}
pub(crate) fn status_fields() -> Vec<(String, String)> {
    DIRECTORY.with_borrow(|d| {
        d.status
            .iter()
            .map(|(id, (title, _))| (id.clone(), title.clone()))
            .collect()
    })
}
pub(crate) fn status_field(
    id: &str,
) -> Option<hanafubuki_agent_app_server_protocol::extensions::StatusField> {
    DIRECTORY.with_borrow(|d| d.status.get(id).map(|(_, field)| *field))
}
pub(crate) fn status_pages() -> Vec<hanafubuki_agent_app_server_protocol::extensions::ReportPage> {
    DIRECTORY.with_borrow(|d| d.status_pages.clone())
}
pub(crate) fn choices() -> Arc<Vec<Arc<Choice>>> {
    DIRECTORY.with_borrow(|d| d.commands.clone())
}
pub(crate) fn settings_pages() -> Vec<&'static PageOverride> {
    DIRECTORY.with_borrow(|d| d.pages.clone())
}

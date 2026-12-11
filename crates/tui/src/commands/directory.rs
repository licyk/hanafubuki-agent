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
    commands: Arc<Vec<Arc<Choice>>>,
    pages: Vec<&'static PageOverride>,
}

impl Directory {
    fn new() -> Self {
        let mut dir = Self {
            host: None,
            native: Vec::new(),
            peer: Vec::new(),
            commands: Arc::default(),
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
        self.commands = Arc::new(self.native.iter().chain(&self.peer).cloned().collect());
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
pub(crate) fn replace_peer(catalog: ActionCatalog) {
    DIRECTORY.with_borrow_mut(|d| {
        d.peer = catalog
            .actions
            .into_iter()
            .filter(|action| {
                action.placements.contains(&ActionPlacement::Slash)
                    || action.placements.contains(&ActionPlacement::Sidebar)
            })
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
pub(crate) fn choices() -> Arc<Vec<Arc<Choice>>> {
    DIRECTORY.with_borrow(|d| d.commands.clone())
}
pub(crate) fn settings_pages() -> Vec<&'static PageOverride> {
    DIRECTORY.with_borrow(|d| d.pages.clone())
}

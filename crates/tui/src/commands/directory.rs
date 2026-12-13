use super::{PageOverride, BUILTINS};
use hanafubuki_agent_app_server_protocol::extensions::{
    ActionCatalog, ActionDescriptor, ActionInput, ActionPlacement,
};
use hanafubuki_agent_ui_host::{Command, CommandHandle, Intent, PluginDef, UiHost};
use std::{cell::RefCell, fmt, sync::Arc};

#[derive(Clone)]
pub(crate) struct Choice {
    pub name: String,
    pub aliases: Vec<String>,
    pub description: String,
    pub inline_args: bool,
    pub target: Target,
}

#[derive(Clone)]
pub(crate) enum Target {
    Builtin,
    Native(CommandHandle, Option<String>),
    Server(Arc<ActionDescriptor>, u64),
}
impl Choice {
    pub(crate) fn accepts_images(&self) -> bool {
        matches!(self.target, Target::Builtin) && matches!(self.name.as_str(), "plan" | "side")
    }

    pub fn is_current(&self) -> bool {
        lookup(&self.name).is_some_and(|c| match (&c.target, &self.target) {
            (Target::Builtin, Target::Builtin) => true,
            (Target::Native(a, _), Target::Native(b, _)) => a.same_registration(b),
            (Target::Server(a, _), Target::Server(b, _)) => Arc::ptr_eq(a, b),
            _ => false,
        })
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str))
    }

    /// A plugin without an available short alias still needs a visible row.
    pub(crate) fn completion_names(&self, qualified: bool) -> impl Iterator<Item = &str> {
        let short_only = !qualified
            && self.name.contains(':')
            && self.aliases.iter().any(|alias| !alias.contains(':'));
        self.names()
            .filter(move |name| !short_only || !name.contains(':'))
    }
}
impl fmt::Debug for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}
impl Eq for Choice {}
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
    trajectory_available: bool,
    by_name: std::collections::BTreeMap<String, Arc<Choice>>,
    conflicts: Vec<String>,
    commands: Arc<Vec<Arc<Choice>>>,
    usage: std::collections::HashMap<String, usize>,
    sidebar: Arc<Vec<Arc<Choice>>>,
    components: Arc<Vec<Arc<Choice>>>,
    status: std::collections::BTreeMap<
        String,
        (
            String,
            hanafubuki_agent_app_server_protocol::extensions::StatusField,
        ),
    >,
    status_pages: Vec<hanafubuki_agent_app_server_protocol::extensions::ReportPage>,
    hidden: Vec<String>,
    aliases: Vec<String>,
    pages: Vec<&'static PageOverride>,
}

impl Directory {
    fn empty() -> Self {
        Self {
            host: None,
            native: Vec::new(),
            peer: Vec::new(),
            peer_revision: Some(0),
            trajectory_available: true,
            by_name: Default::default(),
            conflicts: Vec::new(),
            commands: Arc::default(),
            usage: Default::default(),
            sidebar: Arc::default(),
            components: Arc::default(),
            status: Default::default(),
            status_pages: vec![],
            hidden: Vec::new(),
            aliases: Vec::new(),
            pages: Vec::new(),
        }
    }
    fn new() -> Self {
        let mut dir = Self::empty();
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
            matches!(choice.target, Target::Builtin)
                || (!self.hidden.contains(&choice.name)
                    && (choice.name != crate::plugins::trajectory::COMMAND
                        || self.trajectory_available))
        };
        let local_names: std::collections::HashSet<_> = self
            .native
            .iter()
            .flat_map(|choice| choice.names())
            .collect();
        self.conflicts = self.peer.iter().filter(|choice| local_names.contains(choice.name.as_str()))
            .map(|choice| format!("Server action /{} conflicts with a local UI command and is hidden in this client.", choice.name)).collect();
        let entries = self
            .native
            .iter()
            .chain(
                self.peer
                    .iter()
                    .filter(|choice| !local_names.contains(choice.name.as_str())),
            )
            .filter(visible);
        self.by_name = entries
            .clone()
            .map(|choice| (choice.name.clone(), choice.clone()))
            .collect();
        self.commands = Arc::new(
            entries
                .clone()
                .filter(|c| match &c.target {
                    Target::Native(_, Some(_)) => false,
                    Target::Server(a, _) => a.placements.contains(&ActionPlacement::Slash),
                    _ => true,
                })
                .cloned()
                .collect(),
        );
        self.components = Arc::new(
            entries
                .clone()
                .filter(|c| match &c.target {
                    Target::Builtin => false,
                    Target::Native(_, _) => true,
                    Target::Server(action, _) => {
                        !action.placements.is_empty()
                            || action.status_field.is_some()
                            || !action.status_pages.is_empty()
                    }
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
        self.apply_aliases();
    }

    fn apply_aliases(&mut self) {
        if self.aliases.is_empty()
            && !self
                .by_name
                .contains_key(crate::plugins::trajectory::COMMAND)
        {
            return;
        }
        let commands = Arc::make_mut(&mut self.commands);
        let mut names: std::collections::HashSet<String> = commands
            .iter()
            .flat_map(|command| command.names().map(str::to_owned))
            .collect();
        for entry in &self.aliases {
            let Some((alias, target)) = entry.split_once('=') else {
                self.conflicts.push(format!(
                    "Invalid tui.commandAliases entry {entry}; expected short=owner:command."
                ));
                continue;
            };
            let (alias, target) = (alias.trim(), target.trim());
            if alias.is_empty()
                || alias.contains(['/', ':'])
                || alias.chars().any(char::is_whitespace)
                || !target.contains(':')
            {
                self.conflicts.push(format!("Invalid tui.commandAliases entry {entry}; expected a short name and a qualified command."));
                continue;
            }
            let Some(choice) = commands.iter_mut().find(|choice| choice.name == target) else {
                continue;
            };
            if !names.insert(alias.into()) {
                self.conflicts.push(format!("The extension alias /{alias} is already in use; /{target} keeps its qualified name."));
                continue;
            }
            Arc::make_mut(choice).aliases.push(alias.into());
        }
        if !names.contains("trajectory") {
            if let Some(choice) = commands.iter_mut().find(|c| {
                c.name == crate::plugins::trajectory::COMMAND
                    && matches!(c.target, Target::Native(_, None))
            }) {
                Arc::make_mut(choice).aliases.push("trajectory".into());
            }
        }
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
            if !builtin {
                for page in &spec.settings_pages {
                    self.native.push(Arc::new(Choice {
                        name: format!("{}/{}", spec.name, page),
                        aliases: Vec::new(),
                        description: format!("{} · {page}", spec.description),
                        inline_args: false,
                        target: Target::Native(handle.clone(), Some(page.clone())),
                    }));
                }
            }
            self.native.push(Arc::new(Choice {
                name: spec.name.clone(),
                aliases: spec.aliases.clone(),
                description: spec.description.clone(),
                inline_args: spec.inline_args,
                target: if builtin {
                    Target::Builtin
                } else {
                    Target::Native(handle, None)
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
    let mut dir = Directory::empty();
    dir.host = Some(host);
    dir.refresh();
    Installed(Some(DIRECTORY.with(|d| d.replace(dir))))
}
pub(crate) fn refresh() {
    DIRECTORY.with_borrow_mut(Directory::refresh);
}
pub(crate) fn trajectory_available(available: bool) {
    DIRECTORY.with_borrow_mut(|d| {
        if d.trajectory_available != available {
            d.trajectory_available = available;
            d.merge();
        }
    });
}
pub(crate) fn reset_peer(connected: bool) {
    DIRECTORY.with_borrow_mut(|d| {
        d.peer_revision = connected.then_some(0);
        d.peer.clear();
        d.merge();
    });
}
pub(crate) fn replace_peer(catalog: ActionCatalog) -> bool {
    DIRECTORY.with_borrow_mut(|d| {
        if d.peer_revision.is_none_or(|rev| rev >= catalog.revision) {
            return false;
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
                    target: Target::Server(Arc::new(action), catalog.revision),
                })
            })
            .collect();
        d.merge();
        true
    })
}
pub(crate) fn set_preferences(hidden: &[String], aliases: &[String]) -> bool {
    DIRECTORY.with_borrow_mut(|d| {
        if d.hidden == hidden && d.aliases == aliases {
            return false;
        }
        d.hidden = hidden.to_vec();
        d.aliases = aliases.to_vec();
        d.merge();
        true
    })
}
pub(crate) fn sidebar() -> Arc<Vec<Arc<Choice>>> {
    DIRECTORY.with_borrow(|d| d.sidebar.clone())
}
pub(crate) fn components() -> Arc<Vec<Arc<Choice>>> {
    DIRECTORY.with_borrow(|d| d.components.clone())
}
pub(crate) fn lookup(name: &str) -> Option<Arc<Choice>> {
    DIRECTORY.with_borrow(|d| d.by_name.get(name).cloned())
}
pub(crate) fn conflicts() -> Vec<String> {
    DIRECTORY.with_borrow(|d| d.conflicts.clone())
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
pub(crate) fn set_usage(recent: &[String]) {
    DIRECTORY.with_borrow_mut(|d| {
        d.usage.clear();
        for name in recent {
            *d.usage.entry(name.clone()).or_default() += 1;
        }
    });
}

pub(crate) fn menu_choices() -> Arc<Vec<Arc<Choice>>> {
    DIRECTORY.with_borrow(|d| {
        let mut commands = d.commands.clone();
        if !d.usage.is_empty() {
            Arc::make_mut(&mut commands).sort_by_cached_key(|command| {
                std::cmp::Reverse(
                    command
                        .names()
                        .filter_map(|name| d.usage.get(name))
                        .sum::<usize>(),
                )
            });
        }
        commands
    })
}

pub(crate) fn choices() -> Arc<Vec<Arc<Choice>>> {
    DIRECTORY.with_borrow(|d| d.commands.clone())
}
pub(crate) fn settings_pages() -> Vec<&'static PageOverride> {
    DIRECTORY.with_borrow(|d| d.pages.clone())
}

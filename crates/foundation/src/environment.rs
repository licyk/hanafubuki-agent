//! Shared environment overlays for native child processes.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::RwLock;

/// Ordered environment overlays applied to processes created after the
/// replacement.
///
/// The immutable inherited overlay repairs ambient process state before a
/// caller's explicit environment is applied. The replaceable final overlay is
/// applied after the caller and is reserved for application-wide authorities
/// such as the proxy runtime. This is a domain-neutral child-process primitive:
/// it deliberately does not mutate the current process environment, and
/// existing children retain the environment captured when they were spawned.
#[derive(Clone)]
pub struct ChildProcessEnvironment {
    inherited: Arc<HashMap<String, Option<String>>>,
    entries: Arc<RwLock<HashMap<String, Option<String>>>>,
    proxy: Arc<RwLock<ProxyEnvironment>>,
}

#[derive(Default)]
struct ProxyEnvironment {
    defaults: HashMap<String, Option<String>>,
    enforced: HashMap<String, Option<String>>,
}

impl Default for ChildProcessEnvironment {
    fn default() -> Self {
        Self {
            inherited: Arc::new(HashMap::new()),
            entries: Default::default(),
            proxy: Default::default(),
        }
    }
}

impl ChildProcessEnvironment {
    pub fn with_inherited_overlay(inherited: HashMap<String, Option<String>>) -> Self {
        Self {
            inherited: Arc::new(inherited),
            entries: Default::default(),
            proxy: Default::default(),
        }
    }

    pub fn inherited_snapshot(&self) -> HashMap<String, Option<String>> {
        self.inherited.as_ref().clone()
    }

    pub fn replace(&self, entries: HashMap<String, Option<String>>) {
        *self.entries.write() = entries;
    }

    pub fn set_proxy_environment(
        &self,
        defaults: HashMap<String, Option<String>>,
        enforced: HashMap<String, Option<String>>,
    ) {
        *self.proxy.write() = ProxyEnvironment { defaults, enforced };
    }

    pub fn apply_proxy_defaults(&self, env: &mut HashMap<String, Option<String>>, inherit: bool) {
        let defaults = self.proxy.read();
        let host = self.entries.read();
        let configured = |name: &str, values: &HashMap<String, Option<String>>| {
            values.keys().any(|key| key.eq_ignore_ascii_case(name))
        };
        let present = |name: &str, env: &HashMap<String, Option<String>>| {
            configured(name, env)
                || configured(name, &host)
                || (inherit && configured(name, &self.inherited))
        };
        let has_all = present("ALL_PROXY", env);
        for (name, value) in &defaults.defaults {
            let covered = has_all && matches!(name.as_str(), "HTTP_PROXY" | "HTTPS_PROXY");
            if !covered && !present(name, env) {
                env.insert(name.clone(), value.clone());
                if !cfg!(windows) {
                    env.insert(name.to_ascii_lowercase(), value.clone());
                }
            }
        }
    }
    pub fn snapshot(&self) -> HashMap<String, Option<String>> {
        let mut entries = self.entries.read().clone();
        entries.extend(self.proxy.read().enforced.clone());
        entries
    }
}

#[cfg(test)]
mod tests;

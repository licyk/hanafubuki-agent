use super::{bypass, endpoint, host_port, ProxyRoutes};
use std::collections::HashMap;

#[cfg(target_os = "linux")]
pub(super) fn detect(manager: &super::ExecutorManager) -> ProxyRoutes {
    if let Some(text) = super::output(
        manager,
        &["gsettings", "list-recursively", "org.gnome.system.proxy"],
    ) {
        if let Some(routes) = gnome(&text) {
            return routes;
        }
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")));
    config
        .and_then(|p| {
            hanafubuki_agent_foundation::paths::ResolvedPath::resolve(p.join("kioslaverc")).ok()
        })
        .and_then(|p| std::fs::read_to_string(p.system()).ok())
        .and_then(|s| kde(&s))
        .unwrap_or_default()
}

pub(super) fn gnome(text: &str) -> Option<ProxyRoutes> {
    let mut fields = HashMap::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, ' ');
        if let (Some(schema), Some(key), Some(value)) = (parts.next(), parts.next(), parts.next()) {
            fields.insert((schema, key), value.trim().trim_matches('\''));
        }
    }
    let root = "org.gnome.system.proxy";
    if fields.get(&(root, "mode")) != Some(&"manual") {
        return None;
    }
    let pair = |schema, scheme| {
        host_port(
            fields.get(&(schema, "host"))?,
            fields.get(&(schema, "port"))?,
            scheme,
        )
    };
    let http = pair("org.gnome.system.proxy.http", "http");
    let socks = pair("org.gnome.system.proxy.socks", "socks5h");
    let https = if fields.get(&(root, "use-same-proxy")) == Some(&"true") {
        http.clone()
    } else {
        pair("org.gnome.system.proxy.https", "http")
    };
    let bypass = bypass(
        fields
            .get(&(root, "ignore-hosts"))
            .unwrap_or(&"")
            .trim_matches(['[', ']'])
            .split(','),
    );
    (http.is_some() || https.is_some() || socks.is_some()).then_some(ProxyRoutes {
        http,
        https,
        all: socks,
        bypass,
        exclude_simple: false,
    })
}

pub(super) fn kde(text: &str) -> Option<ProxyRoutes> {
    let mut active = false;
    let mut fields = HashMap::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            active = line == "[Proxy Settings]";
            continue;
        }
        if active {
            if let Some((k, v)) = line.split_once('=') {
                fields.insert(k.trim(), v.trim());
            }
        }
    }
    if fields.get("ProxyType") != Some(&"1") {
        return None;
    }
    let addr = |key, scheme| {
        let mut pieces = fields.get(key)?.split_whitespace();
        let host = pieces.next()?;
        match pieces.next() {
            Some(port) => endpoint(&format!("{host}:{port}"), scheme),
            None => endpoint(host, scheme),
        }
    };
    Some(ProxyRoutes {
        http: addr("httpProxy", "http"),
        https: addr("httpsProxy", "http"),
        all: addr("socksProxy", "socks5h"),
        bypass: bypass(fields.get("NoProxyFor").unwrap_or(&"").split(',')),
        exclude_simple: false,
    })
}

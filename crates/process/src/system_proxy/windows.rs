use super::{bypass, endpoint, ProxyRoutes};

#[cfg(windows)]
pub(super) fn detect() -> ProxyRoutes {
    let Ok(key) = windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
    else {
        return ProxyRoutes::default();
    };
    if key.get_u32("ProxyEnable").ok() != Some(1) {
        return ProxyRoutes::default();
    }
    parse(
        &key.get_string("ProxyServer").unwrap_or_default(),
        &key.get_string("ProxyOverride").unwrap_or_default(),
    )
}

pub(super) fn parse(servers: &str, exceptions: &str) -> ProxyRoutes {
    let mut routes = ProxyRoutes::default();
    for entry in servers.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        match entry.split_once('=') {
            None => routes.all = endpoint(entry, "http"),
            Some((key, value)) => match key.trim().to_ascii_lowercase().as_str() {
                "http" => routes.http = endpoint(value, "http"),
                "https" => routes.https = endpoint(value, "http"),
                "socks" => routes.all = endpoint(value, "socks5h"),
                _ => {}
            },
        }
    }
    let exceptions = exceptions.split(';').map(str::trim);
    routes.exclude_simple = exceptions
        .clone()
        .any(|s| s.eq_ignore_ascii_case("<local>"));
    routes.bypass = bypass(exceptions.filter(|s| !s.eq_ignore_ascii_case("<local>")));
    routes
}

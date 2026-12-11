//! Discover the serving user's static proxy settings without changing the process environment.
use crate::executor::ExecutorManager;
use hanafubuki_agent_foundation::proxy::{HttpProxy, ProxyRoutes};

#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(any(target_os = "macos", test))]
mod macos;
#[cfg(any(windows, test))]
mod windows;

#[derive(Clone, Default)]
pub struct SystemProxy {
    pub http: HttpProxy,
    /// Desktop routes missing from the inherited environment.
    pub desktop: ProxyRoutes,
}

impl SystemProxy {
    pub fn detect(manager: &ExecutorManager) -> Self {
        if std::env::var_os("REQUEST_METHOD").is_some() {
            return Self {
                http: HttpProxy::Detected(ProxyRoutes::default()),
                desktop: Default::default(),
            };
        }
        let get = |name: &str| {
            std::env::var(name)
                .or_else(|_| std::env::var(name.to_ascii_lowercase()))
                .ok()
        };
        let env = ProxyRoutes {
            http: get("HTTP_PROXY").and_then(|v| endpoint(&v, "http")),
            https: get("HTTPS_PROXY").and_then(|v| endpoint(&v, "http")),
            all: get("ALL_PROXY").and_then(|v| endpoint(&v, "http")),
            bypass: get("NO_PROXY").unwrap_or_default(),
            exclude_simple: false,
        };
        let mut desktop = if env.all.is_some() || (env.http.is_some() && env.https.is_some()) {
            ProxyRoutes::default()
        } else {
            platform(manager)
        };
        if env.http.is_some() {
            desktop.http = None;
        }
        if env.https.is_some() {
            desktop.https = None;
        }
        if !desktop.bypass.is_empty() && !env.bypass.is_empty() {
            desktop.bypass = format!("{},{}", env.bypass, desktop.bypass);
        }
        let routes = ProxyRoutes {
            http: env.http.or(desktop.http.clone()),
            https: env.https.or(desktop.https.clone()),
            all: env.all.or(desktop.all.clone()),
            bypass: if desktop.bypass.is_empty() {
                env.bypass
            } else {
                desktop.bypass.clone()
            },
            exclude_simple: desktop.exclude_simple,
        };
        Self {
            http: HttpProxy::Detected(routes),
            desktop,
        }
    }
}

fn platform(_manager: &ExecutorManager) -> ProxyRoutes {
    #[cfg(target_os = "linux")]
    return linux::detect(_manager);
    #[cfg(target_os = "macos")]
    return macos::parse(&output(_manager, &["/usr/sbin/scutil", "--proxy"]).unwrap_or_default());
    #[cfg(windows)]
    return windows::detect();
    #[allow(unreachable_code)]
    ProxyRoutes::default()
}

fn endpoint(raw: &str, default_scheme: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let (scheme, authority) = raw.split_once("://").unwrap_or((default_scheme, raw));
    let scheme = match scheme {
        "socks" => "socks5h",
        "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h" => scheme,
        _ => return None,
    };
    let text = format!("{scheme}://{authority}");
    let url = url::Url::parse(&text).ok()?;
    (url.host().is_some()
        && url.port() != Some(0)
        && matches!(url.path(), "" | "/")
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(text)
}

#[cfg(any(unix, test))]
fn host_port(host: &str, port: &str, scheme: &str) -> Option<String> {
    let port = port.parse::<u16>().ok().filter(|&n| n > 0)?;
    let host = host.trim_matches('\'');
    if host.is_empty() {
        return None;
    }
    if host.parse::<std::net::Ipv6Addr>().is_ok() {
        endpoint(&format!("[{host}]:{port}"), scheme)
    } else {
        endpoint(&format!("{host}:{port}"), scheme)
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn output(manager: &ExecutorManager, argv: &[&str]) -> Option<String> {
    use crate::executor::{manager::run_and_wait, EnvironmentInheritance, ExecutorStartRequest};
    let request = ExecutorStartRequest {
        command: argv.iter().map(|s| s.to_string()).collect(),
        executor_id: None,
        cwd: None,
        environment_inheritance: EnvironmentInheritance::Inherit,
        env: Default::default(),
        io_mode: Default::default(),
        stream_stdin: false,
        stream_output: true,
        cols: None,
        rows: None,
        timeout_ms: Some(2000),
        output_bytes_cap: None,
    };
    let out = run_and_wait(manager, request, std::time::Duration::from_secs(2)).ok()?;
    (out.exit_code == Some(0)).then_some(out.output)
}

fn bypass(items: impl Iterator<Item = impl AsRef<str>>) -> String {
    items
        .map(|s| {
            s.as_ref()
                .trim()
                .trim_matches(['\'', '"'])
                .trim_start_matches("*.")
                .to_owned()
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests;

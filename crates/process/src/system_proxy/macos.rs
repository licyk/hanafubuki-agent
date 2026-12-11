use super::{bypass, host_port, ProxyRoutes};
use std::collections::HashMap;

pub(super) fn parse(text: &str) -> ProxyRoutes {
    let mut fields = HashMap::new();
    let mut exceptions = Vec::new();
    let mut in_list = false;
    let mut nested = 0usize;
    for line in text.lines().map(str::trim) {
        if nested > 0 {
            if line.ends_with('{') {
                nested += 1;
            } else if line == "}" {
                nested -= 1;
            }
            continue;
        }
        if line == "}" {
            in_list = false;
            continue;
        }
        if let Some((key, value)) = line.split_once(" : ") {
            if key == "ExceptionsList" {
                in_list = true;
            } else if value.ends_with('{') {
                nested = 1;
            } else if in_list {
                exceptions.push(value);
            } else {
                fields.insert(key, value);
            }
        }
    }
    let addr = |enabled, host, port, scheme| {
        if fields.get(enabled) != Some(&"1") {
            return None;
        }
        host_port(fields.get(host)?, fields.get(port)?, scheme)
    };
    ProxyRoutes {
        http: addr("HTTPEnable", "HTTPProxy", "HTTPPort", "http"),
        https: addr("HTTPSEnable", "HTTPSProxy", "HTTPSPort", "http"),
        all: addr("SOCKSEnable", "SOCKSProxy", "SOCKSPort", "socks5h"),
        bypass: bypass(exceptions.into_iter()),
        exclude_simple: fields.get("ExcludeSimpleHostnames") == Some(&"1"),
    }
}

//! A resolved routing snapshot shared by HTTP transports and process launchers.
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyRoutes {
    pub http: Option<String>,
    pub https: Option<String>,
    pub all: Option<String>,
    pub bypass: String,
    pub exclude_simple: bool,
}

impl std::fmt::Debug for ProxyRoutes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyRoutes")
            .field("http", &self.http.is_some())
            .field("https", &self.https.is_some())
            .field("all", &self.all.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode", content = "address")]
pub enum HttpProxy {
    #[default]
    System,
    Detected(ProxyRoutes),
    Disabled,
    Explicit(String),
}

impl std::fmt::Debug for HttpProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::System => "System",
            Self::Detected(_) => "Detected(<redacted>)",
            Self::Disabled => "Disabled",
            Self::Explicit(_) => "Explicit(<redacted>)",
        })
    }
}

#[cfg(feature = "http-proxy")]
impl HttpProxy {
    pub fn configure(
        &self,
        builder: reqwest::ClientBuilder,
        manual_bypass: Option<&str>,
    ) -> Result<reqwest::ClientBuilder, reqwest::Error> {
        Ok(match self {
            Self::System => builder,
            Self::Disabled => builder.no_proxy(),
            Self::Explicit(address) => builder.proxy(
                reqwest::Proxy::all(address)?
                    .no_proxy(manual_bypass.and_then(reqwest::NoProxy::from_string)),
            ),
            Self::Detected(routes) => {
                let routes = routes.clone();
                let bypass = reqwest::NoProxy::from_string(&routes.bypass);
                let proxy = reqwest::Proxy::custom(move |target| {
                    if routes.exclude_simple
                        && target.host_str().is_some_and(|h| !h.contains(['.', ':']))
                    {
                        return None;
                    }
                    match target.scheme() {
                        "http" => routes.http.as_ref(),
                        "https" => routes.https.as_ref(),
                        _ => None,
                    }
                    .or(routes.all.as_ref())
                    .cloned()
                })
                .no_proxy(bypass);
                builder.no_proxy().proxy(proxy)
            }
        })
    }
}

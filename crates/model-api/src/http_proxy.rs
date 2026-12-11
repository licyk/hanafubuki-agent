//! The model transports and metadata catalog use the same proxy and loopback exceptions.
use crate::port::{ModelError, ModelResult};
pub use hanafubuki_agent_foundation::proxy::HttpProxy as ModelHttpProxy;
pub(crate) fn configure(
    proxy: &ModelHttpProxy,
    builder: reqwest::ClientBuilder,
) -> ModelResult<reqwest::ClientBuilder> {
    proxy
        .configure(builder, Some("localhost,127.0.0.0/8,::1"))
        .map_err(|_| ModelError::InvalidRequest("the proxy is not usable".into()))
}

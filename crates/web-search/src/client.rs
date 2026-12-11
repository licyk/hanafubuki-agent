use reqwest::ClientBuilder;

use crate::model::WebSearchProxy;

pub(crate) fn apply_proxy(
    builder: ClientBuilder,
    proxy: &WebSearchProxy,
) -> Result<ClientBuilder, ()> {
    proxy.configure(builder, None).map_err(|_| ())
}

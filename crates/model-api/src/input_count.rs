use crate::streaming::{authenticated_request, wait_cancelled, Authentication};
use crate::ModelProvider;
use hanafubuki_agent_foundation::cancellation::CancellationToken;
use reqwest::{Client, Method, Url};
use serde_json::Value;

/// A compatible gateway can implement sampling without implementing the protocol's count method.
pub(crate) async fn count(
    client: &Client,
    provider: &ModelProvider,
    endpoint: Url,
    auth: Authentication,
    body: Value,
    field: &str,
    cancellation: CancellationToken,
) -> Option<u64> {
    let request = authenticated_request(client, provider, Method::POST, endpoint, auth)
        .ok()?
        .json(&body)
        .timeout(provider.timeouts().request_establishment);
    tokio::select! {
        _ = wait_cancelled(&cancellation) => None,
        count = async {
            let response = request.send().await.ok()?.error_for_status().ok()?;
            response.json::<Value>().await.ok()?.get(field)?.as_u64()
        } => count,
    }
}

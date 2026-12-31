use super::*;

/// Sends a request and waits for its answer.
pub(crate) async fn request(
    shared: &Arc<Shared>,
    writer: &Writer,
    method: &str,
    params: Value,
    config: &RemoteConfig,
) -> Result<Value, String> {
    request_frame(shared, writer, method, params, config)
        .await?
        .map_err(|error| error.to_string())
}

/// A dropped view can stop waiting before the server finishes a page.
/// Do not keep its response channel on the connection.
struct PendingRequest<'a> {
    shared: &'a Shared,
    id: u64,
    waiting: bool,
}
impl Drop for PendingRequest<'_> {
    fn drop(&mut self) {
        if self.waiting {
            self.shared.requests.lock().remove(&self.id);
        }
    }
}

pub(crate) async fn request_frame(
    shared: &Arc<Shared>,
    writer: &Writer,
    method: &str,
    params: Value,
    config: &RemoteConfig,
) -> Result<RpcReply, String> {
    if let Some(reason) = shared.closed_reason() {
        return Err(format!("the peer connection is closed: {reason}"));
    }
    let wait_for_work = matches!(
        method,
        protocol::method::METHOD_SESSION_COMPACT
            | protocol::method::METHOD_SESSION_RECAP
            | protocol::method::METHOD_ADVISOR_CONSULT
            | protocol::method::METHOD_SESSION_TITLE_SUGGEST
            | protocol::method::METHOD_SESSION_COMPOSER_PREDICTION
            | protocol::method::METHOD_REVIEW_START
            | protocol::method::METHOD_REVIEW_CANCEL
    ) || (method == protocol::method::METHOD_MAINTENANCE
        && params
            .get("action")
            .is_some_and(|action| action == "update"))
        || (method == protocol::method::METHOD_SESSION_SHELL
            && params.get("turn").is_some_and(|turn| !turn.is_null()));
    let id = shared.next_request_id();
    let (sender, receiver) = oneshot::channel();
    shared.requests.lock().insert(id, sender);
    let mut pending = PendingRequest {
        shared,
        id,
        waiting: true,
    };
    writer.send(
        serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
    )?;
    let reply = if wait_for_work {
        receiver.await
    } else {
        let timeout = Duration::from_secs(config.request_timeout_seconds.max(1));
        tokio::time::timeout(timeout, receiver).await.map_err(|_| {
            format!(
                "the {method} request timed out after {} s",
                config.request_timeout_seconds
            )
        })?
    };
    pending.waiting = false;
    reply.map_err(|_| format!("the {method} request was abandoned"))?
}

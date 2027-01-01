//! HTTP client for invoking a running v2 extension's local server
//! (`http://127.0.0.1:<port>`), including SSE progress streaming for tool calls.

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::Value;

#[derive(Clone)]
pub(crate) struct ExtensionClient {
    base_url: String,
    token: String,
    http: reqwest::Client,
}

impl ExtensionClient {
    pub(crate) fn new(port: u16, token: String) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .no_proxy()
            .build()
            .map_err(|error| format!("cannot construct extension HTTP client: {error}"))?;
        Ok(Self {
            base_url: format!("http://127.0.0.1:{port}"),
            token,
            http,
        })
    }

    pub(crate) async fn health(&self, timeout: Duration) -> Result<(), String> {
        let response = self
            .http
            .get(format!("{}/health", self.base_url))
            .bearer_auth(&self.token)
            .timeout(timeout)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(format!("health check returned HTTP {}", response.status()))
        }
    }

    #[allow(dead_code, reason = "wired in phase 2 dynamic contribution dispatch")]
    pub(crate) async fn post_json(
        &self,
        path: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let response = self
            .http
            .post(format!("{}{path}", self.base_url))
            .bearer_auth(&self.token)
            .json(body)
            .timeout(timeout)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(|error| error.to_string())?;
        if !status.is_success() {
            let text = String::from_utf8_lossy(&bytes);
            if let Ok(err_json) = serde_json::from_slice::<Value>(&bytes) {
                if let Some(msg) = err_json.get("error").and_then(Value::as_str) {
                    return Err(msg.to_string());
                }
            }
            return Err(format!("HTTP {status}: {}", text.trim()));
        }
        serde_json::from_slice(&bytes).map_err(|error| format!("invalid JSON response: {error}"))
    }

    /// Invokes `POST /v2/tool/invoke`, accepting either a plain JSON response
    /// or `text/event-stream` SSE (`event: progress` + `event: result`).
    #[allow(dead_code, reason = "wired in phase 2 dynamic tool invocation")]
    pub(crate) async fn invoke_tool_stream<F>(
        &self,
        body: &Value,
        timeout: Duration,
        mut on_progress: F,
    ) -> Result<Value, String>
    where
        F: FnMut(Value),
    {
        let response = self
            .http
            .post(format!("{}/v2/tool/invoke", self.base_url))
            .bearer_auth(&self.token)
            .header(
                reqwest::header::ACCEPT,
                "text/event-stream, application/json",
            )
            .json(body)
            .timeout(timeout)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status();
        let is_sse = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|ct| ct.contains("text/event-stream"));
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            if let Ok(err_json) = serde_json::from_str::<Value>(&text) {
                if let Some(msg) = err_json.get("error").and_then(Value::as_str) {
                    return Err(msg.to_string());
                }
            }
            return Err(format!("HTTP {status}: {}", text.trim()));
        }
        if !is_sse {
            return response
                .json::<Value>()
                .await
                .map_err(|error| format!("invalid JSON tool response: {error}"));
        }
        read_sse_result(response, &mut on_progress).await
    }

    pub(crate) async fn shutdown(&self) {
        let _ = self
            .http
            .post(format!("{}/v2/shutdown", self.base_url))
            .bearer_auth(&self.token)
            .timeout(Duration::from_secs(2))
            .send()
            .await;
    }
}

#[allow(dead_code, reason = "wired in phase 2 dynamic tool invocation")]
async fn read_sse_result<F>(
    response: reqwest::Response,
    on_progress: &mut F,
) -> Result<Value, String>
where
    F: FnMut(Value),
{
    let mut stream = response.bytes_stream();
    let mut buffer = String::new();
    let mut event_name = String::new();
    let mut data_lines: Vec<String> = Vec::new();
    let mut final_result: Option<Value> = None;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|error| format!("SSE read error: {error}"))?;
        buffer.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim_end_matches('\r').to_string();
            buffer.drain(..=pos);
            if line.is_empty() {
                if !data_lines.is_empty() {
                    let payload = data_lines.join("\n");
                    if let Ok(value) = serde_json::from_str::<Value>(&payload) {
                        match event_name.as_str() {
                            "progress" => on_progress(value),
                            "error" => {
                                let msg = value
                                    .get("error")
                                    .and_then(Value::as_str)
                                    .unwrap_or("extension tool error");
                                return Err(msg.to_string());
                            }
                            "result" | "" => final_result = Some(value),
                            _ => {}
                        }
                    }
                    event_name.clear();
                    data_lines.clear();
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("event:") {
                event_name = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("data:") {
                data_lines.push(rest.trim_start().to_string());
            }
        }
    }
    final_result.ok_or_else(|| "SSE stream ended without a result event".to_string())
}

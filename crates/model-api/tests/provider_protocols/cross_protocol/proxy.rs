//! Every protocol's requests, and the model listing, go through the
//! Provider's proxy: the request reaches the proxy naming the Provider's
//! whole URL, at a host that does not resolve; one on this machine is
//! reached directly.

use hanafubuki_agent_model_api::{ModelApiProtocol, ModelCatalogClient, ModelHttpProxy};

use super::*;

const PROVIDER: &str = "http://provider.invalid/v1";

/// A Provider at [`PROVIDER`], whose requests go through `proxy`.
fn proxied(proxy: &FakeHttpServer) -> ModelProvider {
    let origin = proxy.base_url().trim_end_matches("/v1").to_string();
    ModelProvider::new(ModelEndpoint::parse(PROVIDER).unwrap(), None)
        .with_proxy(ModelHttpProxy::Explicit(origin))
}

#[tokio::test]
async fn every_protocol_and_the_listing_go_through_the_proxy() {
    let refusal = br#"{"error":{"code":"context_length_exceeded","message":"maximum context length exceeded"}}"#;
    let responses =
        FakeHttpServer::start(vec![PlannedResponse::status(400, refusal.to_vec())]).await;
    let chat = FakeHttpServer::start(vec![PlannedResponse::status(400, refusal.to_vec())]).await;
    let anthropic =
        FakeHttpServer::start(vec![PlannedResponse::status(400, refusal.to_vec())]).await;
    let listing = FakeHttpServer::start(vec![PlannedResponse::status(
        200,
        br#"{"data":[{"id":"proxied-model"}]}"#.to_vec(),
    )])
    .await;

    for transport in [
        Box::new(ResponsesModelTransport::new(proxied(&responses)).unwrap()) as Box<dyn ModelPort>,
        Box::new(ChatCompletionsModelTransport::new(proxied(&chat)).unwrap()),
        Box::new(AnthropicMessagesModelTransport::new(proxied(&anthropic)).unwrap()),
    ] {
        assert!(matches!(
            transport
                .stream(fixture_request(), CancellationToken::default())
                .await,
            Err(ModelError::ContextWindowExceeded { .. })
        ));
    }
    let entries = ModelCatalogClient::new(proxied(&listing))
        .unwrap()
        .list(
            ModelApiProtocol::ChatCompletions,
            CancellationToken::default(),
        )
        .await
        .unwrap()
        .entries;
    assert_eq!(entries[0].id, "proxied-model");

    for (proxy, path) in [
        (&responses, "/responses"),
        (&chat, "/chat/completions"),
        (&anthropic, "/messages"),
        (&listing, "/models"),
    ] {
        let [request] = proxy.requests().try_into().unwrap();
        assert!(
            request.path.starts_with(PROVIDER) && request.path.ends_with(path),
            "{} did not reach the proxy as {PROVIDER}…{path}",
            request.path
        );
    }
}

/// A Provider on this machine (Ollama, LM Studio) is reached directly
/// though a proxy URL is set: nothing answers at the proxy, and the
/// loopback server gets the request.
#[tokio::test]
async fn a_loopback_provider_is_reached_around_the_proxy() {
    let refusal = br#"{"error":{"code":"context_length_exceeded","message":"maximum context length exceeded"}}"#;
    let local = FakeHttpServer::start(vec![PlannedResponse::status(400, refusal.to_vec())]).await;
    // Nothing listens on the discard port.
    let transport = ChatCompletionsModelTransport::new(
        provider(&local).with_proxy(ModelHttpProxy::Explicit("http://127.0.0.1:9".into())),
    )
    .unwrap();

    assert!(matches!(
        transport
            .stream(fixture_request(), CancellationToken::default())
            .await,
        Err(ModelError::ContextWindowExceeded { .. })
    ));
    let [request] = local.requests().try_into().unwrap();
    assert_eq!(request.path, "/v1/chat/completions");
}

/// A proxy URL that cannot be used fails the transport's construction
/// without naming the URL, which may hold credentials.
#[test]
fn an_unusable_proxy_is_refused_without_naming_it() {
    let provider = ModelProvider::new(ModelEndpoint::parse(PROVIDER).unwrap(), None)
        .with_proxy(ModelHttpProxy::Explicit("not a proxy:secret".to_string()));
    let error = ChatCompletionsModelTransport::new(provider)
        .err()
        .unwrap()
        .to_string();
    assert!(!error.contains("secret"), "{error}");
    assert_eq!(
        format!(
            "{:?}",
            ModelHttpProxy::Explicit("http://user:secret@proxy".to_string())
        ),
        "Explicit(<redacted>)"
    );
}

#[tokio::test]
async fn detected_routes_apply_auth_bypass_and_https_connect_to_the_selected_proxy() {
    use hanafubuki_agent_foundation::proxy::ProxyRoutes;
    let direct = FakeHttpServer::start(vec![PlannedResponse::status(200, "direct")]).await;
    let http = FakeHttpServer::start(vec![PlannedResponse::status(200, "proxy")]).await;
    let https = FakeHttpServer::start(vec![PlannedResponse::status(403, "")]).await;
    let routes = ProxyRoutes {
        http: Some(
            http.base_url()
                .trim_end_matches("/v1")
                .replace("://", "://test:pass@"),
        ),
        https: Some(https.base_url().trim_end_matches("/v1").into()),
        bypass: "127.0.0.0/8".into(),
        exclude_simple: true,
        ..Default::default()
    };
    let client = ModelHttpProxy::Detected(routes)
        .configure(reqwest::Client::builder(), None)
        .unwrap()
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(direct.base_url())
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "direct"
    );
    assert_eq!(
        client
            .get(PROVIDER)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "proxy"
    );
    assert!(client
        .get("https://provider.invalid/path")
        .send()
        .await
        .is_err());
    assert_eq!(direct.requests()[0].path, "/v1");
    assert!(!direct.requests()[0]
        .headers
        .contains_key("proxy-authorization"));
    assert_eq!(
        http.requests()[0].headers["proxy-authorization"],
        "Basic dGVzdDpwYXNz"
    );
    assert_eq!(https.requests()[0].method, "CONNECT");
    assert_eq!(https.requests()[0].path, "provider.invalid:443");
}

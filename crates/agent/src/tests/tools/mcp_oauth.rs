//! The browser login of an OAuth MCP server: the loopback receives the
//! authorization server's redirect, against the OAuth fixture, with a test
//! playing the browser.

use super::mcp::mcp_application;
use super::*;
use crate::McpServerWriteRequest;
use hanafubuki_agent_mcp::test_support::oauth::{oauth_config, start_oauth_fixture};
use hanafubuki_agent_mcp::{McpOAuthPhase, McpServerConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;

#[tokio::test]
async fn an_oauth_login_completes_on_the_browsers_redirect() {
    let (base, fixture) = start_oauth_fixture().await;
    let paths = test_paths("mcp-oauth-login");
    let application = mcp_application(&paths);
    let server = configure(&application, oauth_config(&base)).await;
    let (login, authorization) = start_login(&application, &server, std::future::pending());
    let authorization = authorization.await.unwrap();

    let redirect = &authorization["redirect_uri"];
    assert!(redirect.starts_with("http://127.0.0.1:"), "{redirect}");
    assert!(redirect.ends_with("/callback"), "{redirect}");
    let favicon = browse(&redirect.replace("/callback", "/favicon.ico")).await;
    assert!(favicon.starts_with("HTTP/1.1 404"), "{favicon}");
    let mut callback = url::Url::parse(redirect).unwrap();
    callback
        .query_pairs_mut()
        .append_pair("code", "fixture-code")
        .append_pair("state", &authorization["state"])
        .append_pair("iss", &base);
    let page = browse(callback.as_str()).await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains("You can close this tab."), "{page}");

    let snapshot = login.await.unwrap().unwrap();
    assert_eq!(phase(&snapshot, &server), McpOAuthPhase::Authorized);
    fixture.abort();
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

/// Every OAuth request goes through the proxy in use, the token refresh
/// among them: the server is at a host that does not resolve, reached only
/// through the fixture answering as a proxy (it serves every path, and
/// builds its URLs from the `Host` the proxied request names). Through a
/// proxy nothing answers, the refresh fails and the login is kept.
#[tokio::test]
async fn an_oauth_refresh_goes_through_the_proxy() {
    const SERVER: &str = "http://oauth.invalid";
    let (proxy, fixture) = start_oauth_fixture().await;
    let paths = test_paths("mcp-oauth-refresh-proxy");
    let application = mcp_application(&paths);
    application
        .apply_proxy_policy(&hanafubuki_agent_mcp::McpHttpProxyPolicy::Explicit(
            proxy.clone(),
        ))
        .await
        .unwrap();
    let server = configure(&application, oauth_config(SERVER)).await;
    let (login, authorization) = start_login(&application, &server, std::future::pending());
    let authorization = authorization.await.unwrap();
    let mut callback = url::Url::parse(&authorization["redirect_uri"]).unwrap();
    callback
        .query_pairs_mut()
        .append_pair("code", "fixture-code")
        .append_pair("state", &authorization["state"])
        .append_pair("iss", SERVER);
    browse(callback.as_str()).await;
    login.await.unwrap().unwrap();

    let refreshed = application
        .mcp_oauth_refresh(server.id.clone())
        .await
        .unwrap();
    assert_eq!(phase(&refreshed, &server), McpOAuthPhase::Authorized);

    // Nothing listens on the discard port.
    application
        .apply_proxy_policy(&hanafubuki_agent_mcp::McpHttpProxyPolicy::Explicit(
            "http://127.0.0.1:9".into(),
        ))
        .await
        .unwrap();
    assert!(application
        .mcp_oauth_refresh(server.id.clone())
        .await
        .is_err());
    fixture.abort();
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

/// A refusal from the authorization server, or a cancellation, ends the login
/// with its reason, cancels the flow and closes the loopback.
#[tokio::test]
async fn a_refused_or_cancelled_oauth_login_cancels_its_flow() {
    let (base, fixture) = start_oauth_fixture().await;
    let paths = test_paths("mcp-oauth-login-refused");
    let application = mcp_application(&paths);
    let server = configure(&application, oauth_config(&base)).await;

    let (login, authorization) = start_login(&application, &server, std::future::pending());
    let authorization = authorization.await.unwrap();
    let mut callback = url::Url::parse(&authorization["redirect_uri"]).unwrap();
    callback
        .query_pairs_mut()
        .append_pair("error", "access_denied")
        .append_pair("error_description", "The user said no");
    let page = browse(callback.as_str()).await;
    assert!(page.starts_with("HTTP/1.1 400"), "{page}");
    let error = login.await.unwrap().unwrap_err();
    assert!(error.contains("access_denied: The user said no"), "{error}");
    let snapshot = application.mcp_snapshot().await.unwrap();
    assert_eq!(phase(&snapshot, &server), McpOAuthPhase::LoggedOut);

    let (cancel, cancelled) = oneshot::channel::<()>();
    let (login, authorization) = start_login(&application, &server, async {
        let _ = cancelled.await;
    });
    let redirect = authorization.await.unwrap()["redirect_uri"].clone();
    assert_eq!(
        phase(&application.mcp_snapshot().await.unwrap(), &server),
        McpOAuthPhase::Authorizing
    );
    cancel.send(()).unwrap();
    let error = login.await.unwrap().unwrap_err();
    assert_eq!(error, "the OAuth login was cancelled");
    assert_eq!(
        phase(&application.mcp_snapshot().await.unwrap(), &server),
        McpOAuthPhase::LoggedOut
    );
    // A process another test spawns at that moment can hold a copy of the
    // listener until it execs: the port refuses connections soon after.
    let port = url::Url::parse(&redirect).unwrap().port().unwrap();
    let deadline = Instant::now() + TEST_WAIT;
    while tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_ok()
    {
        assert!(Instant::now() < deadline, "the loopback is not closed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    fixture.abort();
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

/// Writes `server`, disabled so nothing connects it on the side.
async fn configure(
    application: &AgentMcpApplication,
    mut server: McpServerConfig,
) -> McpServerConfig {
    server.enabled = false;
    let current = application.mcp_snapshot().await.unwrap();
    application
        .mcp_write_server(McpServerWriteRequest {
            expected_revision: current.settings.revision,
            server: server.clone(),
        })
        .await
        .unwrap();
    server
}

type Login = tokio::task::JoinHandle<Result<McpApplicationSnapshot, String>>;

/// Starts a login of `server`; the second value is the query of the
/// authorization URL it hands to the browser.
fn start_login(
    application: &AgentMcpApplication,
    server: &McpServerConfig,
    cancelled: impl std::future::Future<Output = ()> + Send + 'static,
) -> (Login, oneshot::Receiver<BTreeMap<String, String>>) {
    let (authorization, opened) = oneshot::channel();
    let application = application.clone();
    let server_id = server.id.clone();
    let login = tokio::spawn(async move {
        application
            .mcp_oauth_login(
                server_id,
                move |url| {
                    let query = url::Url::parse(url)
                        .unwrap()
                        .query_pairs()
                        .into_owned()
                        .collect();
                    authorization.send(query).unwrap();
                },
                cancelled,
            )
            .await
    });
    (login, opened)
}

/// What a browser gets for `url`.
async fn browse(url: &str) -> String {
    let url = url::Url::parse(url).unwrap();
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", url.port().unwrap()))
        .await
        .unwrap();
    let target = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    };
    stream
        .write_all(
            format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: text/html\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

fn phase(snapshot: &McpApplicationSnapshot, server: &McpServerConfig) -> McpOAuthPhase {
    snapshot
        .oauth
        .iter()
        .find(|status| status.server_id == server.id)
        .unwrap()
        .phase
}

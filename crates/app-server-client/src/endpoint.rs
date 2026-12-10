use crate::RemoteMode;
use rustls_platform_verifier::BuilderVerifierExt;
use std::sync::Arc;
use tokio_tungstenite::{tungstenite::http::Uri, Connector};

pub(crate) fn label(endpoint: &str, mode: RemoteMode) -> String {
    if mode == RemoteMode::Socket || endpoint.is_empty() {
        return endpoint.into();
    }
    let Ok(uri) = endpoint.parse::<Uri>() else {
        return "remote endpoint".into();
    };
    let (Some(scheme), Some(authority)) = (uri.scheme_str(), uri.authority()) else {
        return "remote endpoint".into();
    };
    let host = authority.as_str().rsplit('@').next().unwrap_or_default();
    format!("{scheme}://{host}{}", uri.path())
}

pub(crate) fn connector(uri: &Uri) -> Result<Option<Connector>, String> {
    if uri.scheme_str() != Some("wss") {
        return Ok(None);
    }
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::aws_lc_rs::default_provider()));
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .and_then(|builder| builder.with_platform_verifier())
        .map_err(|error| format!("could not configure WebSocket TLS: {error}"))?
        .with_no_client_auth();
    Ok(Some(Connector::Rustls(Arc::new(tls))))
}

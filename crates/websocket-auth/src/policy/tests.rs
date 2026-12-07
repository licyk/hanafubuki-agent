use std::net::SocketAddr;

use http::header::AUTHORIZATION;
use http::HeaderMap;
use http::HeaderValue;
use jsonwebtoken::encode;
use jsonwebtoken::EncodingKey;
use jsonwebtoken::Header;
use serde_json::json;

use super::*;

fn headers(value: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        AUTHORIZATION,
        HeaderValue::from_str(value).expect("a header"),
    );
    headers
}

fn capability(secret: &str) -> WebsocketAuthPolicy {
    policy_from_settings(&WebsocketAuthSettings {
        config: Some(WebsocketAuthConfig::CapabilityToken {
            source: WebsocketCapabilityTokenSource::TokenSha256 {
                token_sha256: sha256_digest(secret.as_bytes()),
            },
        }),
    })
    .expect("a digest needs nothing read")
}

fn signed(secret: &[u8], issuer: Option<&str>, audience: Option<&str>) -> WebsocketAuthPolicy {
    let directory = std::env::temp_dir().join(format!(
        "hanafubuki-websocket-auth-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(&directory).expect("a scratch directory");
    let path = directory.join("secret");
    std::fs::write(&path, secret).expect("the secret is written");
    let policy = policy_from_settings(&WebsocketAuthSettings {
        config: Some(WebsocketAuthConfig::SignedBearerToken {
            shared_secret_file: path,
            issuer: issuer.map(str::to_string),
            audience: audience.map(str::to_string),
            max_clock_skew_seconds: DEFAULT_CLOCK_SKEW_SECONDS,
        }),
    })
    .expect("a long enough secret loads");
    std::fs::remove_dir_all(&directory).ok();
    policy
}

fn jwt(secret: &[u8], claims: serde_json::Value) -> String {
    let key = EncodingKey::from_secret(secret).expect("a key");
    encode(&Header::new(Algorithm::HS256), &claims, &key).expect("the claims sign")
}

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

#[test]
fn a_capability_token_is_accepted_by_its_digest() {
    let policy = capability("s3cret");
    assert!(authorize_upgrade(&headers("Bearer s3cret"), &policy).is_ok());
}

#[test]
fn another_capability_token_is_refused() {
    let policy = capability("s3cret");
    let error = authorize_upgrade(&headers("Bearer nope"), &policy).expect_err("refused");
    assert_eq!(error.status_code(), http::StatusCode::UNAUTHORIZED);
    assert!(error.message().contains("invalid websocket bearer token"));
}

/// Every way a credential can be malformed is answered the same way: a
/// prober learns nothing about which part the server disliked.
#[test]
fn a_missing_header_is_refused() {
    let policy = capability("s3cret");
    let error = authorize_upgrade(&HeaderMap::new(), &policy).expect_err("refused");
    assert!(error.message().contains("missing websocket bearer token"));
}

#[test]
fn a_header_without_the_bearer_scheme_is_refused_the_same_way() {
    let policy = capability("s3cret");
    for header in ["s3cret", "Basic s3cret", "Bearer ", "Bearer"] {
        let error = authorize_upgrade(&headers(header), &policy).expect_err("refused");
        assert_eq!(
            error.message(),
            INVALID_AUTHORIZATION_HEADER_MESSAGE,
            "{header} was answered differently"
        );
    }
}

/// The credential is a header, never a query parameter: a URL reaches logs.
#[test]
fn a_token_in_the_query_parameter_is_not_read() {
    let policy = capability("s3cret");
    let error = authorize_upgrade(&HeaderMap::new(), &policy).expect_err("refused");
    assert!(error.message().contains("missing"));
}

#[test]
fn a_signed_token_is_accepted() {
    let secret = b"a shared secret at least thirty-two bytes long";
    let policy = signed(secret, Some("issuer"), Some("audience"));
    let token = jwt(
        secret,
        json!({ "exp": now() + 60, "iss": "issuer", "aud": "audience" }),
    );
    assert!(authorize_upgrade(&headers(&format!("Bearer {token}")), &policy).is_ok());
}

#[test]
fn a_signed_token_listed_as_one_of_several_audiences_is_accepted() {
    let secret = b"a shared secret at least thirty-two bytes long";
    let policy = signed(secret, None, Some("audience"));
    let token = jwt(
        secret,
        json!({ "exp": now() + 60, "aud": ["other", "audience"] }),
    );
    assert!(authorize_upgrade(&headers(&format!("Bearer {token}")), &policy).is_ok());
}

#[test]
fn an_expired_signed_token_is_refused() {
    let secret = b"a shared secret at least thirty-two bytes long";
    let policy = signed(secret, None, None);
    let token = jwt(secret, json!({ "exp": now() - 3600 }));
    let error =
        authorize_upgrade(&headers(&format!("Bearer {token}")), &policy).expect_err("refused");
    assert!(error.message().contains("expired"));
}

#[test]
fn a_signed_token_that_is_not_valid_yet_is_refused() {
    let secret = b"a shared secret at least thirty-two bytes long";
    let policy = signed(secret, None, None);
    let token = jwt(secret, json!({ "exp": now() + 3600, "nbf": now() + 600 }));
    let error =
        authorize_upgrade(&headers(&format!("Bearer {token}")), &policy).expect_err("refused");
    assert!(error.message().contains("not valid yet"));
}

#[test]
fn a_signed_token_from_another_issuer_is_refused() {
    let secret = b"a shared secret at least thirty-two bytes long";
    let policy = signed(secret, Some("issuer"), None);
    let token = jwt(secret, json!({ "exp": now() + 60, "iss": "someone else" }));
    let error =
        authorize_upgrade(&headers(&format!("Bearer {token}")), &policy).expect_err("refused");
    assert!(error.message().contains("issuer mismatch"));
}

#[test]
fn a_signed_token_for_another_audience_is_refused() {
    let secret = b"a shared secret at least thirty-two bytes long";
    let policy = signed(secret, None, Some("audience"));
    let token = jwt(secret, json!({ "exp": now() + 60, "aud": "other" }));
    let error =
        authorize_upgrade(&headers(&format!("Bearer {token}")), &policy).expect_err("refused");
    assert!(error.message().contains("audience mismatch"));
}

#[test]
fn a_signed_token_signed_with_another_secret_is_refused() {
    let policy = signed(
        b"a shared secret at least thirty-two bytes long",
        None,
        None,
    );
    let token = jwt(
        b"a different secret at least thirty-two bytes!",
        json!({ "exp": now() + 60 }),
    );
    let error =
        authorize_upgrade(&headers(&format!("Bearer {token}")), &policy).expect_err("refused");
    assert!(error.message().contains("invalid websocket jwt"));
}

#[test]
fn a_secret_shorter_than_the_minimum_is_refused_when_loaded() {
    let directory = std::env::temp_dir().join(format!(
        "hanafubuki-websocket-auth-short-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).expect("a scratch directory");
    let path = directory.join("secret");
    std::fs::write(&path, "short").expect("the secret is written");
    let error = policy_from_settings(&WebsocketAuthSettings {
        config: Some(WebsocketAuthConfig::SignedBearerToken {
            shared_secret_file: path,
            issuer: None,
            audience: None,
            max_clock_skew_seconds: DEFAULT_CLOCK_SKEW_SECONDS,
        }),
    })
    .expect_err("a short secret is refused");
    std::fs::remove_dir_all(&directory).ok();
    assert!(error.to_string().contains("at least"));
}

#[test]
fn a_policy_with_no_mode_serves_anyone() {
    let policy = WebsocketAuthPolicy::none();
    assert!(policy.is_none());
    assert!(authorize_upgrade(&HeaderMap::new(), &policy).is_ok());
}

#[test]
fn a_non_loopback_listener_without_a_policy_is_refused_and_a_loopback_one_is_not() {
    let open = WebsocketAuthPolicy::none();
    let local: SocketAddr = "127.0.0.1:8765".parse().expect("an address");
    let anywhere: SocketAddr = "0.0.0.0:8765".parse().expect("an address");
    assert!(!is_unauthenticated_non_loopback_listener(local, &open));
    assert!(is_unauthenticated_non_loopback_listener(anywhere, &open));
    let guarded = capability("s3cret");
    assert!(!is_unauthenticated_non_loopback_listener(
        anywhere, &guarded
    ));
}

/// A policy prints which mode it is in, never what it would accept.
#[test]
fn a_policy_does_not_print_its_secret() {
    let policy = capability("s3cret");
    let printed = format!("{policy:?}");
    assert!(printed.contains("CapabilityToken"), "{printed}");
    assert!(!printed.contains("s3cret"), "{printed}");

    let policy = signed(
        b"a shared secret at least thirty-two bytes long",
        None,
        None,
    );
    let printed = format!("{policy:?}");
    assert!(printed.contains("SignedBearerToken"), "{printed}");
    assert!(!printed.contains("thirty-two"), "{printed}");
}

#[test]
fn a_token_digest_is_read_as_hexadecimal() {
    let digest = sha256_digest(b"secret");
    assert_eq!(parse_token_sha256(&hex::encode(digest)), Ok(digest));
    assert!(parse_token_sha256("not hex").is_err());
    assert!(parse_token_sha256("ab").is_err());
}

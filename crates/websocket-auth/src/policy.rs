//! The two modes and what each accepts: the material a policy is loaded with,
//! and the check a connection's credential goes through.

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;

use constant_time_eq::constant_time_eq_32;
use http::header::AUTHORIZATION;
use http::HeaderMap;
use http::StatusCode;
use jsonwebtoken::decode;
use jsonwebtoken::Algorithm;
use jsonwebtoken::DecodingKey;
use jsonwebtoken::Validation;
use serde::Deserialize;
use sha2::Digest;
use sha2::Sha256;
use time::OffsetDateTime;

/// The skew a signed token may be off by, when the caller names none: two
/// hosts' clocks never agree exactly.
pub const DEFAULT_CLOCK_SKEW_SECONDS: u64 = 30;
/// A shared secret shorter than this is not worth signing with.
pub const MINIMUM_SECRET_BYTES: usize = 32;
/// What every malformed credential is answered with: telling a prober which
/// part was wrong tells it something about the server.
const INVALID_AUTHORIZATION_HEADER_MESSAGE: &str = "invalid authorization header";

/// The mode and its material, as the caller configured it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebsocketAuthSettings {
    pub config: Option<WebsocketAuthConfig>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebsocketAuthConfig {
    CapabilityToken {
        source: WebsocketCapabilityTokenSource,
    },
    SignedBearerToken {
        shared_secret_file: PathBuf,
        issuer: Option<String>,
        audience: Option<String>,
        max_clock_skew_seconds: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebsocketCapabilityTokenSource {
    TokenFile { token_file: PathBuf },
    TokenSha256 { token_sha256: [u8; 32] },
}

/// The loaded policy. Empty serves anyone who reaches the port, which a
/// caller allows only where that is safe.
#[derive(Clone, Debug, Default)]
pub struct WebsocketAuthPolicy {
    mode: Option<Mode>,
}

#[derive(Clone)]
enum Mode {
    CapabilityToken {
        token_sha256: [u8; 32],
    },
    SignedBearerToken {
        shared_secret: Vec<u8>,
        issuer: Option<String>,
        audience: Option<String>,
        max_clock_skew_seconds: i64,
    },
}

impl std::fmt::Debug for Mode {
    /// A policy prints which mode it is in, never what it would accept.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CapabilityToken { .. } => formatter
                .debug_struct("CapabilityToken")
                .finish_non_exhaustive(),
            Self::SignedBearerToken { .. } => formatter
                .debug_struct("SignedBearerToken")
                .finish_non_exhaustive(),
        }
    }
}

impl WebsocketAuthPolicy {
    /// The policy that asks nothing of a caller: what a loopback listener
    /// serves with.
    pub fn none() -> Self {
        Self::default()
    }

    /// The policy that accepts exactly `token`, as a capability token: the
    /// form a caller already holding the secret configures without a file.
    pub fn capability_token(token: &str) -> Self {
        Self {
            mode: Some(Mode::CapabilityToken {
                token_sha256: sha256_digest(token.as_bytes()),
            }),
        }
    }

    /// Whether no credential is asked for.
    pub fn is_none(&self) -> bool {
        self.mode.is_none()
    }
}

/// A refused credential: the status the handshake is answered with, and a
/// message that says no more than it must.
#[derive(Debug)]
pub struct WebsocketAuthError {
    status_code: StatusCode,
    message: &'static str,
}

impl WebsocketAuthError {
    pub fn status_code(&self) -> StatusCode {
        self.status_code
    }

    pub fn message(&self) -> &'static str {
        self.message
    }
}

fn unauthorized(message: &'static str) -> WebsocketAuthError {
    WebsocketAuthError {
        status_code: StatusCode::UNAUTHORIZED,
        message,
    }
}

/// Reads the mode's material once. A secret file that cannot be read, or is
/// too short to sign with, is the caller's error and is reported as one.
pub fn policy_from_settings(settings: &WebsocketAuthSettings) -> io::Result<WebsocketAuthPolicy> {
    let mode = match settings.config.as_ref() {
        Some(WebsocketAuthConfig::CapabilityToken { source }) => match source {
            WebsocketCapabilityTokenSource::TokenFile { token_file } => {
                let token = read_trimmed_secret(token_file)?;
                Some(Mode::CapabilityToken {
                    token_sha256: sha256_digest(token.as_bytes()),
                })
            }
            WebsocketCapabilityTokenSource::TokenSha256 { token_sha256 } => {
                Some(Mode::CapabilityToken {
                    token_sha256: *token_sha256,
                })
            }
        },
        Some(WebsocketAuthConfig::SignedBearerToken {
            shared_secret_file,
            issuer,
            audience,
            max_clock_skew_seconds,
        }) => {
            let shared_secret = read_trimmed_secret(shared_secret_file)?.into_bytes();
            if shared_secret.len() < MINIMUM_SECRET_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "a signed-bearer secret must be at least \
                         {MINIMUM_SECRET_BYTES} bytes; {} has {}",
                        shared_secret_file.display(),
                        shared_secret.len()
                    ),
                ));
            }
            let max_clock_skew_seconds = i64::try_from(*max_clock_skew_seconds).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the allowed clock skew must fit in a signed 64-bit integer",
                )
            })?;
            Some(Mode::SignedBearerToken {
                shared_secret,
                issuer: issuer.clone(),
                audience: audience.clone(),
                max_clock_skew_seconds,
            })
        }
        None => None,
    };
    Ok(WebsocketAuthPolicy { mode })
}

/// Whether this listener would serve anyone at all, at an address others can
/// reach. A caller starting a server refuses this rather than binding.
pub fn is_unauthenticated_non_loopback_listener(
    address: SocketAddr,
    policy: &WebsocketAuthPolicy,
) -> bool {
    !address.ip().is_loopback() && policy.mode.is_none()
}

/// Checks the credential in `headers`. A connection is checked as it is
/// upgraded: expiry and revocation are not re-examined once it stands.
pub fn authorize_upgrade(
    headers: &HeaderMap,
    policy: &WebsocketAuthPolicy,
) -> Result<(), WebsocketAuthError> {
    let Some(mode) = policy.mode.as_ref() else {
        return Ok(());
    };
    let token = bearer_token_from_headers(headers)?;
    match mode {
        Mode::CapabilityToken { token_sha256 } => identify_capability(token, [((), *token_sha256)]),
        Mode::SignedBearerToken {
            shared_secret,
            issuer,
            audience,
            max_clock_skew_seconds,
        } => {
            let claims = decode_claims(token, shared_secret)?;
            validate_claims(
                &claims,
                issuer.as_deref(),
                audience.as_deref(),
                *max_clock_skew_seconds,
            )
        }
    }
}

/// The claims a signed token must carry. `sub` and anything else are the
/// issuer's business, not the server's.
#[derive(Deserialize)]
struct Claims {
    exp: i64,
    nbf: Option<i64>,
    iss: Option<String>,
    aud: Option<Audience>,
}

/// `aud` is one name or a list of them.
#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

/// Verifies the signature, and nothing else: the claims are checked by
/// [`validate_claims`], which reports each mismatch with its own reason.
fn decode_claims(token: &str, shared_secret: &[u8]) -> Result<Claims, WebsocketAuthError> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.required_spec_claims.clear();
    validation.validate_exp = false;
    validation.validate_nbf = false;
    validation.validate_aud = false;
    let key = DecodingKey::from_secret(shared_secret)
        .map_err(|_| unauthorized("invalid websocket jwt"))?;
    decode::<Claims>(token, &key, &validation)
        .map(|data| data.claims)
        .map_err(|_| unauthorized("invalid websocket jwt"))
}

fn validate_claims(
    claims: &Claims,
    issuer: Option<&str>,
    audience: Option<&str>,
    max_clock_skew_seconds: i64,
) -> Result<(), WebsocketAuthError> {
    let now = OffsetDateTime::now_utc().unix_timestamp();
    if now > claims.exp.saturating_add(max_clock_skew_seconds) {
        return Err(unauthorized("expired websocket jwt"));
    }
    if let Some(nbf) = claims.nbf {
        if now < nbf.saturating_sub(max_clock_skew_seconds) {
            return Err(unauthorized("websocket jwt is not valid yet"));
        }
    }
    if let Some(expected) = issuer {
        if claims.iss.as_deref() != Some(expected) {
            return Err(unauthorized("websocket jwt issuer mismatch"));
        }
    }
    if let Some(expected) = audience {
        if !audience_matches(claims.aud.as_ref(), expected) {
            return Err(unauthorized("websocket jwt audience mismatch"));
        }
    }
    Ok(())
}

fn audience_matches(audience: Option<&Audience>, expected: &str) -> bool {
    match audience {
        Some(Audience::One(actual)) => actual == expected,
        Some(Audience::Many(actual)) => actual.iter().any(|actual| actual == expected),
        None => false,
    }
}

fn bearer_token_from_headers(headers: &HeaderMap) -> Result<&str, WebsocketAuthError> {
    let raw = headers
        .get(AUTHORIZATION)
        .ok_or_else(|| unauthorized("missing websocket bearer token"))?;
    let header = raw
        .to_str()
        .map_err(|_| unauthorized(INVALID_AUTHORIZATION_HEADER_MESSAGE))?;
    let Some((scheme, token)) = header.split_once(' ') else {
        return Err(unauthorized(INVALID_AUTHORIZATION_HEADER_MESSAGE));
    };
    if !scheme.eq_ignore_ascii_case("Bearer") {
        return Err(unauthorized(INVALID_AUTHORIZATION_HEADER_MESSAGE));
    }
    let token = token.trim();
    if token.is_empty() {
        return Err(unauthorized(INVALID_AUTHORIZATION_HEADER_MESSAGE));
    }
    Ok(token)
}

/// Bind a WebSocket connection to the grant that authenticated its upgrade.
pub fn identify_upgrade<T>(
    headers: &HeaderMap,
    grants: impl IntoIterator<Item = (T, [u8; 32])>,
) -> Result<T, WebsocketAuthError> {
    identify_capability(bearer_token_from_headers(headers)?, grants)
}

/// A private socket supplies the bearer during its dedicated handshake.
pub fn identify_capability<T>(
    token: &str,
    grants: impl IntoIterator<Item = (T, [u8; 32])>,
) -> Result<T, WebsocketAuthError> {
    let presented = sha256_digest(token.as_bytes());
    grants
        .into_iter()
        .find_map(|(identity, digest)| constant_time_eq_32(&digest, &presented).then_some(identity))
        .ok_or_else(|| unauthorized("invalid websocket bearer token"))
}

fn sha256_digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// A secret file's content, without the newline an editor leaves behind.
fn read_trimmed_secret(path: &std::path::Path) -> io::Result<String> {
    std::fs::read_to_string(path)
        .map(|secret| secret.trim().to_string())
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("{} could not be read: {error}", path.display()),
            )
        })
}

/// Reads a hex-encoded SHA-256 digest, as `--ws-token-sha256` takes it.
pub fn parse_token_sha256(value: &str) -> Result<[u8; 32], String> {
    let bytes = hex::decode(value.trim())
        .map_err(|_| "a token digest is 64 hexadecimal characters".to_string())?;
    bytes
        .try_into()
        .map_err(|_| "a token digest is 64 hexadecimal characters".to_string())
}

#[cfg(test)]
mod tests;

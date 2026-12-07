//! The flags `app-server` takes for the credential it checks, and the checks
//! that turn them into [`WebsocketAuthSettings`].
//!
//! Every combination that names one mode's material while asking for the
//! other is refused here, where the person can see which flag was wrong,
//! rather than at the first connection that fails.

use std::path::PathBuf;

use clap::Args;
use clap::ValueEnum;

use crate::{WebsocketAuthConfig, WebsocketAuthSettings, WebsocketCapabilityTokenSource};

/// The authentication mode a listener asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum WebsocketAuthCliMode {
    /// A shared token, compared by its SHA-256 digest.
    CapabilityToken,
    /// A JWT signed with a shared secret.
    SignedBearerToken,
}

/// The credential flags of a listening `app-server`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args)]
pub struct WebsocketAuthArgs {
    /// Authentication mode for incoming WebSocket connections.
    #[arg(long = "ws-auth", value_name = "MODE", value_enum)]
    pub ws_auth: Option<WebsocketAuthCliMode>,

    /// Absolute path to the capability-token file.
    #[arg(long = "ws-token-file", value_name = "PATH")]
    pub ws_token_file: Option<PathBuf>,

    /// Hex-encoded SHA-256 digest of the capability token.
    #[arg(long = "ws-token-sha256", value_name = "HEX")]
    pub ws_token_sha256: Option<String>,

    /// Absolute path to the shared secret file for signed JWT bearer tokens.
    #[arg(long = "ws-shared-secret-file", value_name = "PATH")]
    pub ws_shared_secret_file: Option<PathBuf>,

    /// Expected issuer for signed JWT bearer tokens.
    #[arg(long = "ws-issuer", value_name = "ISSUER")]
    pub ws_issuer: Option<String>,

    /// Expected audience for signed JWT bearer tokens.
    #[arg(long = "ws-audience", value_name = "AUDIENCE")]
    pub ws_audience: Option<String>,

    /// Maximum clock skew when validating signed JWT bearer tokens.
    #[arg(long = "ws-max-clock-skew-seconds", value_name = "SECONDS")]
    pub ws_max_clock_skew_seconds: Option<u64>,
}

impl WebsocketAuthArgs {
    /// The settings these flags describe, or why they cannot describe any.
    pub fn try_into_settings(self) -> Result<WebsocketAuthSettings, String> {
        let normalize = |value: Option<String>| {
            value.and_then(|value| {
                let trimmed = value.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            })
        };
        let config = match self.ws_auth {
            Some(WebsocketAuthCliMode::CapabilityToken) => {
                if self.ws_shared_secret_file.is_some()
                    || self.ws_issuer.is_some()
                    || self.ws_audience.is_some()
                    || self.ws_max_clock_skew_seconds.is_some()
                {
                    return Err(
                        "`--ws-shared-secret-file`, `--ws-issuer`, `--ws-audience` and \
                         `--ws-max-clock-skew-seconds` require `--ws-auth signed-bearer-token`"
                            .to_string(),
                    );
                }
                let source = match (self.ws_token_file, self.ws_token_sha256) {
                    (Some(_), Some(_)) => {
                        return Err("`--ws-token-file` and `--ws-token-sha256` are mutually \
                                    exclusive"
                            .to_string())
                    }
                    (Some(token_file), None) => WebsocketCapabilityTokenSource::TokenFile {
                        token_file: absolute_path("--ws-token-file", token_file)?,
                    },
                    (None, Some(digest)) => WebsocketCapabilityTokenSource::TokenSha256 {
                        token_sha256: crate::parse_token_sha256(&digest).map_err(|error| {
                            format!("`--ws-token-sha256` is not a digest: {error}")
                        })?,
                    },
                    (None, None) => {
                        return Err("`--ws-token-file` or `--ws-token-sha256` is required when \
                                    `--ws-auth capability-token` is set"
                            .to_string())
                    }
                };
                Some(WebsocketAuthConfig::CapabilityToken { source })
            }
            Some(WebsocketAuthCliMode::SignedBearerToken) => {
                if self.ws_token_file.is_some() || self.ws_token_sha256.is_some() {
                    return Err("`--ws-token-file` and `--ws-token-sha256` require \
                         `--ws-auth capability-token`, not `signed-bearer-token`"
                        .to_string());
                }
                let Some(shared_secret_file) = self.ws_shared_secret_file else {
                    return Err("`--ws-shared-secret-file` is required when `--ws-auth \
                                signed-bearer-token` is set"
                        .to_string());
                };
                Some(WebsocketAuthConfig::SignedBearerToken {
                    shared_secret_file: absolute_path(
                        "--ws-shared-secret-file",
                        shared_secret_file,
                    )?,
                    issuer: normalize(self.ws_issuer),
                    audience: normalize(self.ws_audience),
                    max_clock_skew_seconds: self
                        .ws_max_clock_skew_seconds
                        .unwrap_or(crate::DEFAULT_CLOCK_SKEW_SECONDS),
                })
            }
            None => {
                if self.ws_token_file.is_some()
                    || self.ws_token_sha256.is_some()
                    || self.ws_shared_secret_file.is_some()
                    || self.ws_issuer.is_some()
                    || self.ws_audience.is_some()
                    || self.ws_max_clock_skew_seconds.is_some()
                {
                    return Err(
                        "the credential flags require `--ws-auth capability-token` or \
                                `--ws-auth signed-bearer-token`"
                            .to_string(),
                    );
                }
                None
            }
        };
        Ok(WebsocketAuthSettings { config })
    }
}

/// A path a server reads a secret from must not depend on where it was
/// started, so a relative one is refused.
fn absolute_path(flag: &str, path: PathBuf) -> Result<PathBuf, String> {
    if path.is_absolute() {
        return Ok(path);
    }
    Err(format!(
        "`{flag}` must be an absolute path; `{}` is relative",
        path.display()
    ))
}

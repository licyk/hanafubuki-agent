//! Explicit and background release checks share a cache and the same installation advice.
use super::cache::UpdateCache;
use hanafubuki_agent_app_server_protocol::maintenance::UpdateNotice;
use hanafubuki_agent_update::{
    current_version, is_newer, Installation, ManualReason, UpdateAction, Version,
};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The notice of `latest`, with the command that installs it here, where
/// `action` is what can be done.
pub(crate) fn notice(latest: &Version, action: &UpdateAction) -> UpdateNotice {
    UpdateNotice {
        version: latest.to_string(),
        action: action_text(action).to_string(),
    }
}

/// Keeps an explicit check in the same cache the next launch reads.
pub(crate) fn record(
    data_dir: Option<&Path>,
    installation: &Installation,
    latest: &Version,
) -> Option<UpdateNotice> {
    if let Some(data_dir) = data_dir {
        remember(data_dir, latest, now_ms());
    }
    is_newer(latest, &current_version()).then(|| notice(latest, &installation.action()))
}

/// The header's command: the update itself, cargo's for a cargo
/// installation (named on Windows too, where the updater does not run it),
/// else `update --check`, which says what to do.
pub(crate) fn action_text(action: &UpdateAction) -> &'static str {
    match action {
        UpdateAction::Replace => "hanafubuki-agent update",
        UpdateAction::Cargo { .. } | UpdateAction::Manual(ManualReason::CargoOnWindows) => {
            "cargo install --locked hanafubuki-agent-cli"
        }
        UpdateAction::Manual(_) => "hanafubuki-agent update --check",
    }
}

pub(crate) fn remember(data_dir: &Path, latest: &Version, now_ms: u64) {
    let written = UpdateCache::update(data_dir, |cache| {
        cache.latest_version = Some(latest.clone());
        cache.checked_at_ms = Some(now_ms);
    });
    if written.is_err() {
        log::debug!("update check: the cache was not written");
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

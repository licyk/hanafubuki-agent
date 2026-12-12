//! Explicit and background release checks share a cache and the same installation advice.
use super::cache::UpdateCache;
use hanafubuki_agent_app_server_protocol::maintenance::UpdateNotice;
use hanafubuki_agent_update::{is_newer, ManualReason, UpdateAction, Version};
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

/// Compares with the installation on disk, which may be newer than the daemon.
pub(crate) fn record(
    data_dir: Option<&Path>,
    action: &UpdateAction,
    current: &Version,
    latest: &Version,
) -> Option<UpdateNotice> {
    if let Some(data_dir) = data_dir {
        remember(data_dir, latest, now_ms(), |_| true);
    }
    is_newer(latest, current).then(|| notice(latest, action))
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

/// An older launch result must not replace a manual lookup or installation
/// that finished while the launch was waiting for a proxy or release.
pub(crate) fn remember(
    data_dir: &Path,
    latest: &Version,
    now_ms: u64,
    still_current: impl FnOnce(&UpdateCache) -> bool,
) -> bool {
    let mut current = true;
    let written = UpdateCache::update(data_dir, |cache| {
        current = still_current(cache);
        if !current {
            return;
        }
        cache.latest_version = Some(latest.clone());
        cache.checked_at_ms = Some(now_ms);
    });
    if written.is_err() {
        log::debug!("update check: the cache was not written");
    }
    current
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

//! `update`: this executable updated to the latest release, or, with
//! `--check`, only told whether one is newer
//! (site/content/docs/cli-reference.en.mdx, "update"). It reads the proxy
//! from the configuration and starts no Agent: it takes no data
//! directory's lock, so it runs beside a running Agent, which keeps its
//! version until it restarts.

pub(crate) mod cache;
mod install;
pub(crate) mod notices;

use hanafubuki_agent::AgentRuntimeHost;
use hanafubuki_agent_app_server_protocol::maintenance::{MaintenanceReport, UpdateDetails};
use hanafubuki_agent_update::{
    compare, current_version, release_notes_url, Comparison, InstallKind, Installation,
    ManualReason, Release, ReleaseClient, UpdateAction, UpdateError, UpdateProxy, Version,
};

use crate::agent::Standalone;
use crate::cli::GlobalArgs;
use crate::exit::{Failure, SUCCESS};

pub(crate) use install::{install_report, update};

/// The token the release lookup sends, when set; never the download.
const TOKEN_ENV: &str = "GITHUB_TOKEN";
const INSTALLATION_PAGE: &str = "https://licyk.github.io/hanafubuki-agent/docs/installation/";

pub(crate) fn run(global: &GlobalArgs, check: bool, force: bool) -> Result<u8, Failure> {
    // First: once another process replaced the file, Linux reads this
    // process's executable as `<path> (deleted)`.
    let installation = Installation::current().map_err(failure)?;
    let standalone = Standalone::open(global, AgentRuntimeHost::default());
    let proxy = match &standalone {
        Ok(standalone) => proxy(standalone.runtime.config()),
        Err(failure) => {
            eprintln!(
                "warning: the configuration could not be read ({}); the update uses the system \
                 proxy",
                failure.message
            );
            hanafubuki_agent::resolve_http_proxy(hanafubuki_agent::AgentProxy::System)
        }
    };
    let result = client(&proxy).and_then(|client| {
        let data_dir = standalone
            .as_ref()
            .ok()
            .map(|standalone| standalone.runtime.storage_paths().root.clone());
        if check {
            report(&installation, &client, data_dir.as_deref(), None).map(|report| {
                println!("{}", report.output);
                report.code
            })
        } else {
            update(&installation, &client, force, data_dir.as_deref())
        }
    });
    if let Ok(standalone) = standalone {
        standalone.shutdown();
    }
    result
}

/// The configured proxy, or the system's when the settings do not read.
pub(crate) fn proxy(config: &hanafubuki_agent::AgentConfig) -> UpdateProxy {
    hanafubuki_agent::resolve_http_proxy(
        config
            .standalone_settings()
            .map(|settings| settings.network.proxy())
            .unwrap_or_default(),
    )
}

/// The release lookup's client: `GITHUB_TOKEN` when set (D17).
pub(crate) fn client(proxy: &UpdateProxy) -> Result<ReleaseClient, Failure> {
    let token = match std::env::var(TOKEN_ENV) {
        Ok(token) => Some(token),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => return Err(failure(UpdateError::InvalidToken)),
    };
    ReleaseClient::for_this_build(proxy, token).map_err(failure)
}

/// `update --check`: the versions, the executable, how it is installed,
/// and what to do.
pub(crate) fn report(
    installation: &Installation,
    client: &ReleaseClient,
    data_dir: Option<&std::path::Path>,
    installed: Option<Version>,
) -> Result<MaintenanceReport, Failure> {
    let release = client.latest_blocking().map_err(failure)?;
    let action = installation.action();
    let update = details(installation, &action, &release.version, installed.as_ref());
    let current = installed.unwrap_or_else(current_version);
    let notice = notices::record(data_dir, &action, &current, &release.version);
    let fields = [
        ("Current version", current.to_string()),
        ("Latest release", update.latest_version.clone()),
        ("Executable", update.executable.clone()),
        ("Installed as", update.installation.clone()),
        ("Release notes", update.release_notes.clone()),
    ];
    let mut lines: Vec<_> = fields
        .into_iter()
        .map(|(label, value)| format!("{label:<17}{value}"))
        .collect();
    lines.push(String::new());
    lines.push(conclusion(installation, &action, &release, current));
    Ok(MaintenanceReport {
        output: lines.join("\n"),
        code: SUCCESS,
        notice,
        update: Some(update),
        ..Default::default()
    })
}

fn details(
    installation: &Installation,
    action: &UpdateAction,
    latest: &Version,
    installed: Option<&Version>,
) -> UpdateDetails {
    UpdateDetails {
        latest_version: latest.to_string(),
        installed_version: installed.map(ToString::to_string),
        executable: installation.executable().native_text().to_string(),
        installation: installed_as(installation, action),
        release_notes: release_notes_url(latest),
        manual: match action {
            UpdateAction::Manual(reason)
                if compare(latest, installed.unwrap_or(&current_version()))
                    == Comparison::Available =>
            {
                Some(manual(installation, *reason, latest))
            }
            _ => None,
        },
    }
}

fn installed_as(installation: &Installation, action: &UpdateAction) -> String {
    match installation.kind() {
        InstallKind::Release if *action == UpdateAction::Manual(ManualReason::Unwritable) => {
            "a released binary (its directory is not writable)".to_string()
        }
        InstallKind::Release => "a released binary".to_string(),
        InstallKind::Cargo { root, .. } => format!("cargo install (in {})", root.display()),
        InstallKind::Checkout => "a build from a checkout".to_string(),
    }
}

/// `--check`'s last line.
fn conclusion(
    installation: &Installation,
    action: &UpdateAction,
    release: &Release,
    current: Version,
) -> String {
    let latest = &release.version;
    match compare(latest, &current) {
        Comparison::Ahead => format!(
            "This build ({current}) is newer than the latest release ({latest}); nothing to \
             install."
        ),
        Comparison::UpToDate => format!("hanafubuki-agent {latest} is the latest release."),
        Comparison::Available => match action {
            UpdateAction::Replace => format!(
                "An update is available: run `hanafubuki-agent update` to install {latest}."
            ),
            UpdateAction::Cargo { command } => run_to_install(command, latest),
            UpdateAction::Manual(reason) => manual(installation, *reason, latest),
        },
    }
}

/// Why `update` cannot install `latest` here, and what to do instead.
fn manual(installation: &Installation, reason: ManualReason, latest: &Version) -> String {
    let directory = installation
        .executable()
        .native()
        .parent()
        .map(|directory| directory.display().to_string())
        .unwrap_or_default();
    match reason {
        ManualReason::Checkout => format!(
            "This executable was built from a checkout ({directory}): update the checkout and \
             build it again."
        ),
        ManualReason::Unwritable => format!(
            "An update is available, but {directory} is not writable: install {latest} by hand \
             ({INSTALLATION_PAGE}), or run the update as a user who can write there."
        ),
        ManualReason::NoReleaseForPlatform => format!(
            "An update is available, but there is no released binary for this platform: \
             install {latest} the way you installed this one."
        ),
        ManualReason::CargoOnWindows => run_to_install(
            &installation.kind().cargo_command().unwrap_or_default(),
            latest,
        ),
    }
}

fn run_to_install(command: &[String], latest: &Version) -> String {
    format!(
        "An update is available: run `{}` to install {latest}.",
        command.join(" ")
    )
}

fn failure(error: UpdateError) -> Failure {
    Failure::new(error.to_string())
}

#[cfg(test)]
mod tests;

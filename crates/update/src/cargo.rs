//! The update of a `cargo install` (D7): cargo rebuilds it from crates.io.
//! It runs with the person's environment and its output on the terminal,
//! in a directory of its own, so no project's `.cargo/config.toml` or
//! `rust-toolchain.toml` applies. Then the installed file is asked its
//! version: cargo may have installed it elsewhere (`CARGO_INSTALL_ROOT`,
//! `install.root`) and left this one as it was.

use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use semver::Version;

use crate::error::UpdateError;
use crate::install::Installation;
use crate::version::current_version;

/// A spawn that meets the executable another thread's fork briefly holds
/// open for writing (`ETXTBSY`) is tried again this many times, half a
/// second in all: the window ends by itself, as `verify::spawn` says.
const BUSY_ATTEMPTS: u32 = 5;

/// Runs `command` (the action's, `cargo` first; `--force` added with
/// `force`, which reinstalls the same version), waits for it, and returns
/// the version the installed executable then reports: newer than this
/// build, or with `force` any.
pub fn run_cargo(
    installation: &Installation,
    command: &[String],
    force: bool,
) -> Result<Version, UpdateError> {
    run_cargo_on(
        installation,
        command,
        force,
        std::env::var_os("PATH").as_deref(),
    )
}

pub(crate) fn run_cargo_on(
    installation: &Installation,
    command: &[String],
    force: bool,
    path: Option<&OsStr>,
) -> Result<Version, UpdateError> {
    let shown = command.join(" ");
    let cargo = path
        .and_then(find_cargo)
        .ok_or_else(|| UpdateError::CargoNotFound {
            command: shown.clone(),
        })?;
    let start_failed = |error: std::io::Error| UpdateError::CargoStart {
        reason: error.to_string(),
    };
    let directory = tempfile::tempdir().map_err(start_failed)?;
    let mut cargo = Command::new(cargo);
    cargo
        .args(command.iter().skip(1))
        .current_dir(directory.path())
        .stdin(Stdio::null())
        .stdout(Stdio::from(std::io::stderr()));
    if force {
        cargo.arg("--force");
    }
    let status = spawn_cargo(&mut cargo, start_failed)?;
    if !status.success() {
        return Err(UpdateError::CargoFailed {
            command: shown,
            status: status.to_string(),
            current: current_version(),
        });
    }
    installed_after(installation, force)
}

/// Spawns `cargo` and waits for it, retrying a busy executable with a
/// short backoff.
fn spawn_cargo(
    cargo: &mut Command,
    start_failed: impl Fn(std::io::Error) -> UpdateError + Copy,
) -> Result<std::process::ExitStatus, UpdateError> {
    for attempt in 1..=BUSY_ATTEMPTS {
        match cargo.status() {
            Ok(status) => return Ok(status),
            Err(error)
                if error.kind() == io::ErrorKind::ExecutableFileBusy && attempt < BUSY_ATTEMPTS =>
            {
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(start_failed(error)),
        }
    }
    unreachable!("the loop returns on its last attempt")
}

/// The version the installed executable reports after cargo succeeded.
fn installed_after(installation: &Installation, force: bool) -> Result<Version, UpdateError> {
    let executable = installation.executable();
    let reported = installation.installed_version()?;
    let current = current_version();
    match reported {
        Some(version) if force || crate::is_newer(&version, &current) => Ok(version),
        reported => Err(UpdateError::CargoElsewhere {
            executable: executable.native_text().to_string(),
            reported: reported.map(|version| format!("hanafubuki-agent {version}")),
            current,
        }),
    }
}

/// `cargo` in the absolute entries of `path`.
fn find_cargo(path: &OsStr) -> Option<PathBuf> {
    let name = format!("cargo{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(&name))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests;

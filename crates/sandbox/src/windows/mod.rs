// Derived from OpenAI Codex (https://github.com/openai/codex),
// `codex-rs/windows-sandbox-rs/src/lib.rs`
// (`run_windows_sandbox_capture_with_filesystem_overrides`) and
// `src/spawn_prep.rs` (the legacy, unelevated session: its token, its ACL
// rules, its offline environment) at commit `57a808a392`.
// Copyright 2025 OpenAI. Licensed under the Apache License, Version 2.0
// (http://www.apache.org/licenses/LICENSE-2.0).
// Modified for hanafubuki-agent: the helper runs one command with its own
// standard handles and returns its exit status, rather than capturing its
// output; a writable root whose capability ACE cannot be added refuses the
// command rather than running it read-only, while a read-only path whose
// deny cannot be added keeps the access it has; no deny-read paths, logs
// or `CODEX_HOME`.

mod plan;

#[cfg(windows)]
mod acl;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
pub(crate) mod elevated;
#[cfg(all(windows, target_arch = "x86_64"))]
mod msys;
#[cfg(windows)]
mod process;
#[cfg(windows)]
mod token;

#[cfg(windows)]
use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};

/// Runs `request`'s command confined and returns its exit status, or why
/// it could not start; a command that cannot be confined is not started.
///
/// The token restricts writes to the capability SIDs of the writable roots
/// (each granted on its root), the logon session and Everyone; the command
/// reads what its user can. The network is not blocked: without network
/// access the command only gets an offline environment.
#[cfg(windows)]
pub(crate) fn run(request: crate::helper::HelperRequest) -> Result<u32, String> {
    prepare(&request)?;
    let standard = process::Standard {
        input: process::standard_handle(STD_INPUT_HANDLE)?,
        output: process::standard_handle(STD_OUTPUT_HANDLE)?,
        error: process::standard_handle(STD_ERROR_HANDLE)?,
    };
    run_prepared(request, false, standard)
}

#[cfg(windows)]
fn prepare(request: &crate::helper::HelperRequest) -> Result<(), String> {
    let plan = plan::acl_plan(&crate::roots::resolve_roots(&request.writable_roots));
    let capabilities = plan
        .grants
        .iter()
        .map(|grant| token::LocalSid::from_string(&grant.sid))
        .collect::<Result<Vec<_>, _>>()?;
    for deny in &plan.denies {
        for &grant in &deny.grants {
            // A path whose DACL is not ours to change keeps the access its own
            // ACEs give, so the command is confined by them rather than
            // refused: hiding a `.git` under a directory another user owns
            // must not make every command in that root fail.
            match acl::add_deny_write_ace(deny.path.system(), &capabilities[grant]) {
                Ok(()) | Err(acl::AclError::NotWritable) => {}
                Err(acl::AclError::Failed(error)) => {
                    return Err(format!(
                        "cannot keep {} read-only: {error}",
                        deny.path.native_text()
                    ));
                }
            }
        }
    }
    for (grant, sid) in plan.grants.iter().zip(&capabilities) {
        // As in Codex's setup refresh, a writable root whose grant cannot be
        // written is an error rather than a root left as it is: the
        // restricted token writes only where this SID is allowed, so the
        // command would run and fail every write with no reason shown.
        acl::ensure_allow_write_ace(grant.root.system(), sid).map_err(|error| {
            format!(
                "cannot let sandboxed commands write {} ({error}); its owner is \
                 another account, so grant this account full control once, as \
                 administrator: icacls \"{}\" /grant \"{}:(OI)(CI)F\"",
                grant.root.native_text(),
                grant.root.native_text(),
                current_user()
            )
        })?;
    }
    Ok(())
}

/// `DOMAIN\\user`, for the fix [`prepare`] names.
#[cfg(windows)]
fn current_user() -> String {
    let user = std::env::var("USERNAME").unwrap_or_default();
    match std::env::var("USERDOMAIN") {
        Ok(domain) if !domain.is_empty() => format!("{domain}\\{user}"),
        _ => user,
    }
}

#[cfg(windows)]
pub(crate) fn run_prepared(
    request: crate::helper::HelperRequest,
    sandbox_account: bool,
    standard: process::Standard,
) -> Result<u32, String> {
    let command = request
        .command
        .iter()
        .map(|arg| arg.to_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()
        .ok_or("the command must be UTF-8")?;
    let command_line = plan::command_line(&command)?;
    let capabilities = plan::acl_plan(&crate::roots::resolve_roots(&request.writable_roots))
        .grants
        .iter()
        .map(|grant| token::LocalSid::from_string(&grant.sid))
        .collect::<Result<Vec<_>, _>>()?;
    let token = token::restricted_token(&capabilities)?;
    for sid in &capabilities {
        acl::allow_null_device(sid);
    }
    if !request.network_access {
        for (key, value) in plan::offline_environment(|key| std::env::var_os(key).is_some()) {
            std::env::set_var(key, value);
        }
    }
    let desktop = desktop::PrivateDesktop::create()?;
    process::run(&token, &command_line, &desktop, sandbox_account, standard)
}

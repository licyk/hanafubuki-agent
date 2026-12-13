// Derived from Codex windows-sandbox-rs/elevated/runner_client.rs
// (`spawn_runner_transport`: a pipe pair, one in and one out, created by
// the helper and named on the runner's command line) and
// `src/bin/command_runner/win.rs` (`open_pipe`) at 57a808a392, Apache-2.0.
// Modified for hanafubuki-agent: the pipes carry frames (see `ipc.rs`)
// rather than raw stdio, and the helper waits for the runner to open them
// rather than for a ready frame, so a runner that fails before its first
// read is reported with its exit status.

use std::fs::{File, OpenOptions};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::ptr::null_mut;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    GetLastError, LocalFree, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, SetNamedPipeHandleState, PIPE_NOWAIT,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};

use super::super::{process::wide, token::last_error};
use super::{credentials, security};

/// The helper's end of the runner's two pipes: `input` the runner reads,
/// `output` the runner writes.
pub(super) struct Pipes {
    /// The name both pipes share, as the runner's command line carries it.
    pub name: String,
    pub input: File,
    pub output: File,
}

impl Pipes {
    /// Creates both pipes for `account` to reach and no one else.
    pub fn create(account: &str) -> Result<Self, String> {
        let owner = security::current_user_sid()?;
        let sid = security::account_sid(account)?;
        let sid = security::sid_string(sid.as_ptr())?;
        let name = format!(
            r"\\.\pipe\hana-sbx-{:032x}",
            u128::from_le_bytes(credentials::random()?)
        );
        Ok(Self {
            input: create(&format!("{name}-in"), &owner, &sid)?,
            output: create(&format!("{name}-out"), &owner, &sid)?,
            name,
        })
    }

    /// Waits for the runner to open both pipes, reaping it if it exits first.
    pub fn connect(&self, process: HANDLE) -> Result<(), String> {
        for file in [&self.input, &self.output] {
            let mut exited = false;
            loop {
                // Nonblocking connect lets a runner that fails at startup be reaped.
                let connected =
                    unsafe { ConnectNamedPipe(file.as_raw_handle() as HANDLE, null_mut()) };
                let error = unsafe { GetLastError() };
                // A fast runner may already have closed its endpoint. Its buffered
                // output and exit status must still be collected.
                if connected != 0 || error == ERROR_PIPE_CONNECTED || error == ERROR_NO_DATA {
                    break;
                }
                if error != ERROR_PIPE_LISTENING {
                    return Err(last_error("connect sandbox stdio"));
                }
                if exited {
                    let mut code = 0;
                    unsafe { GetExitCodeProcess(process, &mut code) };
                    return Err(format!(
                        "the sandbox runner exited before connecting its IO (status {code:#x})"
                    ));
                }
                // Recheck the pipe after observing exit: the client may have
                // connected and closed between ConnectNamedPipe and this wait.
                exited = unsafe { WaitForSingleObject(process, 25) } != WAIT_TIMEOUT;
                std::thread::sleep(Duration::from_millis(5));
            }
            let mode = PIPE_WAIT;
            if unsafe {
                SetNamedPipeHandleState(
                    file.as_raw_handle() as HANDLE,
                    &mode,
                    null_mut(),
                    null_mut(),
                )
            } == 0
            {
                return Err(last_error("set sandbox pipe mode"));
            }
        }
        Ok(())
    }
}

fn create(name: &str, owner: &str, account: &str) -> Result<File, String> {
    let sddl = wide(&format!("D:P(A;;GA;;;{owner})(A;;GRGW;;;{account})"));
    let mut descriptor = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(last_error("sandbox pipe DACL"));
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let name = wide(name);
    // SAFETY: descriptor and name remain live through pipe creation.
    let pipe = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            0,
            &attributes,
        )
    };
    unsafe { LocalFree(descriptor) };
    if pipe == INVALID_HANDLE_VALUE {
        return Err(last_error("create sandbox stdio pipe"));
    }
    Ok(unsafe { File::from_raw_handle(pipe as _) })
}

/// The runner's end of both pipes, as standard input and output so the
/// frames are read and written through ordinary `File`s.
pub(super) fn attach(name: &str) -> Result<(File, File), String> {
    let input = open(&format!("{name}-in"), true)?;
    let output = open(&format!("{name}-out"), false)?;
    Ok((input, output))
}

fn open(name: &str, read: bool) -> Result<File, String> {
    OpenOptions::new()
        .read(read)
        .write(!read)
        .open(name)
        .map_err(|e| format!("open sandbox pipe {name}: {e}"))
}

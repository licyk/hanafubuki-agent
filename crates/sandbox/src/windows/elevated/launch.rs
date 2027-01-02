// Derived from Codex windows-sandbox-rs/elevated_impl.rs and process.rs
// (57a808a392, Apache-2.0). Log on as the sandbox account, never elevate a command.

use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use hanafubuki_agent_foundation::background_worker::spawn_contained_thread;
use hanafubuki_agent_foundation::module_faults::FaultOwner;
use hanafubuki_agent_foundation::paths::ResolvedPath;
use windows_sys::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Environment::{FreeEnvironmentStringsW, GetEnvironmentStringsW};
use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
use windows_sys::Win32::System::Threading::{
    CreateProcessWithLogonW, GetExitCodeProcess, ResumeThread, TerminateProcess,
    WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, INFINITE,
    PROCESS_INFORMATION, STARTUPINFOW,
};

use super::super::token::LocalSid;
use super::super::{acl, plan, process, token::last_error};
use super::{
    ipc::{self, Frame, Message, Stream},
    pipes::Pipes,
    security, setup,
};
use crate::helper::HelperRequest;

pub(crate) const RUNNER_ARG: &str = "--hanafubuki-agent-sandbox-runner";

pub(crate) fn run(mut request: HelperRequest) -> Result<u32, String> {
    setup::ready()?;
    let install = setup::load(setup::directory()?)?;
    let account = if request.network_access {
        &install.credentials.online
    } else {
        &install.credentials.offline
    };
    let sid = security::account_sid(&account.name)?;
    let group = security::account_sid(&install.credentials.group())?;
    let runner = ResolvedPath::resolve(std::env::current_exe().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let cwd = ResolvedPath::resolve(std::env::current_dir().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let home =
        super::environment::CommandHome::create(&install.root, &sid, &mut request.writable_roots)?;
    let roots = crate::roots::resolve_roots(&request.writable_roots);
    let profile = security::profile()?;
    for root in &roots {
        if !home.owns(&root.root) {
            super::profile::check_root(&profile, &root.root)?;
        }
    }
    super::profile::check_root(&profile, &cwd)?;
    readable(&runner, &sid)?;
    for root in &roots {
        if !home.owns(&root.root) {
            writable(&root.root, &group)?;
        }
    }
    // Inside a writable root the root's own grant covers reading, so a
    // working directory there needs no separate ACE: a worktree whose DACL is
    // not ours to change stays usable instead of being refused twice over.
    if !roots.iter().any(|root| cwd.starts_with(&root.root)) {
        readable(&cwd, &sid)?;
    }
    super::super::prepare(&request)?;
    let mut pipes = Pipes::create(&account.name)?;
    // The command line stops at the pipe name: the Secondary Logon service
    // refuses one longer than 1024 characters, so the request follows as
    // the first frame over the pipe.
    let argv = vec![
        runner.native_text().to_string(),
        RUNNER_ARG.into(),
        pipes.name.clone(),
    ];
    let mut command = process::wide(&plan::command_line(&argv)?);
    let application = process::wide(runner.native_text());
    let cwd = process::wide(cwd.native_text());
    let username = process::wide(&account.name);
    let domain = process::wide(".");
    let password = account.password()?;
    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let job = process::kill_on_close_job()?;
    home.install();
    let environment = inherited_environment()?;
    // SAFETY: all strings live through the call. The child is suspended until
    // its exact process handle belongs to our kill-on-close job. No profile
    // is loaded: the sandbox accounts have none, and asking for one makes
    // the logon service wait on a profile it cannot create (Codex #34629).
    let started = unsafe {
        CreateProcessWithLogonW(
            username.as_ptr(),
            domain.as_ptr(),
            password.0.as_ptr(),
            0,
            application.as_ptr(),
            command.as_mut_ptr(),
            CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            cwd.as_ptr(),
            &startup,
            &mut info,
        )
    };
    if started == 0 {
        return Err(last_error(
            "start sandbox account runner; run /setup-default-sandbox to repair",
        ));
    }
    let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess as _) };
    let thread = unsafe { OwnedHandle::from_raw_handle(info.hThread as _) };
    let child = Child {
        process,
        job: Some(job),
    };
    if unsafe {
        AssignProcessToJobObject(
            child.job.as_ref().ok_or("sandbox job")?.as_raw_handle() as HANDLE,
            child.handle(),
        )
    } == 0
    {
        return Err(last_error("assign sandbox runner to its job"));
    }
    if unsafe { ResumeThread(thread.as_raw_handle() as HANDLE) } == u32::MAX {
        return Err(last_error("resume sandbox runner"));
    }
    pipes.connect(child.handle())?;
    ipc::write(&mut pipes.input, &Frame::spawn(&request)?)?;
    bridge(child, pipes)
}

struct Child {
    process: OwnedHandle,
    job: Option<OwnedHandle>,
}

impl Child {
    fn handle(&self) -> HANDLE {
        self.process.as_raw_handle() as HANDLE
    }

    fn wait(&mut self) -> Result<u32, String> {
        if unsafe { WaitForSingleObject(self.handle(), INFINITE) } != WAIT_OBJECT_0 {
            return Err(last_error("wait for sandbox runner"));
        }
        let mut code = 0;
        if unsafe { GetExitCodeProcess(self.handle(), &mut code) } == 0 {
            return Err(last_error("sandbox runner status"));
        }
        // End descendants before draining pipes they may have inherited.
        self.job.take();
        Ok(code)
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        self.job.take();
        // Also covers failure before the suspended process was assigned to the job.
        unsafe {
            TerminateProcess(self.handle(), 126);
            WaitForSingleObject(self.handle(), INFINITE);
        }
    }
}

fn bridge(mut child: Child, pipes: Pipes) -> Result<u32, String> {
    let Pipes {
        input, mut output, ..
    } = pipes;
    let mut input = input;
    // The helper's stdin, as input frames, until the runner's pipe closes.
    let _stdin = spawn_contained_thread(FaultOwner::Core, "sandbox-stdin", move || {
        let mut stdin = std::io::stdin().lock();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = match stdin.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => read,
            };
            let frame = Frame::new(Message::Input {
                data: buffer[..read].to_vec(),
            });
            if ipc::write(&mut input, &frame).is_err() {
                break;
            }
        }
    })
    .map_err(|e| e.to_string())?;
    // The runner's frames, until it reports the child's exit or a failure.
    let mut code = None;
    while let Some(frame) = ipc::read(&mut output)? {
        match frame.message {
            Message::Ready => {}
            Message::Output { stream, data } => match stream {
                Stream::Stdout => std::io::stdout()
                    .write_all(&data)
                    .map_err(|e| e.to_string())?,
                Stream::Stderr => std::io::stderr()
                    .write_all(&data)
                    .map_err(|e| e.to_string())?,
            },
            Message::Exit { code: reported } => {
                code = Some(reported);
                break;
            }
            Message::Failure { message } => return Err(message),
            Message::Spawn { .. } | Message::Input { .. } | Message::CloseInput => {}
        }
    }
    // The runner exits after its exit frame; its job ends what the command left.
    let status = child.wait()?;
    Ok(code.unwrap_or(status))
}

/// Grants `path` the reads a sandbox account's command needs.
///
/// A DACL this user may not change is left as it is, so the command reads
/// what the path's own ACEs already allow rather than being refused: a
/// directory whose owner is another account (an unresolvable SID, say) must
/// not make every command in it fail. A failure to change a DACL this user
/// may change still refuses the command.
fn readable(path: &ResolvedPath, sid: &LocalSid) -> Result<(), String> {
    grant(path, acl::ensure_allow_read_ace(path.system(), sid), "read")
}

/// Grants `path` the writes a sandbox account's command needs, under the
/// same rule as [`readable`]: an unchanged DACL leaves the path as it was,
/// so the command runs and its writes fail as those ACEs decide.
fn writable(path: &ResolvedPath, sid: &LocalSid) -> Result<(), String> {
    grant(
        path,
        acl::ensure_allow_write_ace(path.system(), sid),
        "write",
    )
}

fn grant(path: &ResolvedPath, result: Result<(), acl::AclError>, verb: &str) -> Result<(), String> {
    match result {
        Ok(()) | Err(acl::AclError::NotWritable) => Ok(()),
        Err(acl::AclError::Failed(error)) => Err(format!(
            "cannot let the sandbox account {verb} {}: {error}",
            path.native_text()
        )),
    }
}

fn inherited_environment() -> Result<Vec<u16>, String> {
    // GetEnvironmentStringsW supplies a sorted, double-NUL-terminated snapshot.
    // A null lpEnvironment would construct the sandbox account's environment,
    // losing the caller's configured PATH and tool-specific variables.
    let block = unsafe { GetEnvironmentStringsW() };
    if block.is_null() {
        return Err(last_error("read command environment"));
    }
    let mut length = 0;
    unsafe {
        while *block.add(length) != 0 || *block.add(length + 1) != 0 {
            length += 1;
        }
        let environment = std::slice::from_raw_parts(block, length + 2).to_vec();
        FreeEnvironmentStringsW(block);
        Ok(environment)
    }
}

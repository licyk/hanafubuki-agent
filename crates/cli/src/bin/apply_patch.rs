//! Delegate to the sibling executable so an in-place Agent update also updates the patch implementation.
use std::{
    env, io,
    process::{Command, ExitCode},
};

fn run() -> io::Result<ExitCode> {
    let agent =
        env::current_exe()?.with_file_name(format!("hanafubuki-agent{}", env::consts::EXE_SUFFIX));
    let mut command = Command::new(agent);
    command
        .args(["apply-patch", "--"])
        .args(env::args_os().skip(1));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    }
    #[cfg(not(unix))]
    {
        Ok(ExitCode::from(command.status()?.code().unwrap_or(1) as u8))
    }
}

fn main() -> ExitCode {
    run().unwrap_or_else(|error| {
        eprintln!("apply_patch: {error}");
        ExitCode::FAILURE
    })
}

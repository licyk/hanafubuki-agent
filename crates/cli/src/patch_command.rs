//! Standalone patch entry point. No Agent runtime, credentials or daemon are needed.
use hanafubuki_agent_workspace_fs::{WorkspaceFsPolicy, WorkspaceFsService};
use std::{
    ffi::OsString,
    io::{self, Read},
    process::ExitCode,
};

pub fn run(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let input = match args.next() {
        Some(value) => {
            if args.next().is_some() {
                eprintln!("apply_patch accepts exactly one argument");
                return ExitCode::from(2);
            }
            match value.into_string() {
                Ok(s) => s,
                Err(_) => {
                    eprintln!("apply_patch requires a UTF-8 PATCH argument");
                    return ExitCode::FAILURE;
                }
            }
        }
        None => {
            let mut s = String::new();
            if let Err(error) = io::stdin().read_to_string(&mut s) {
                eprintln!("Failed to read patch: {error}");
                return ExitCode::FAILURE;
            }
            if s.is_empty() {
                eprintln!("Usage: apply_patch 'PATCH' or supply the patch on stdin");
                return ExitCode::from(2);
            }
            s
        }
    };
    let result = WorkspaceFsPolicy::rooted_at(".", []).and_then(|policy| {
        WorkspaceFsService::new(policy).apply_standalone_patch(&input, &Default::default())
    });
    match result {
        Ok(applied) => {
            println!("Success. Updated the following files:");
            for (kind, paths) in [
                ('A', applied.added),
                ('M', applied.modified),
                ('D', applied.deleted),
            ] {
                for path in paths {
                    println!("{kind} {path}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

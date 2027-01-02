//! `hanafubuki-agent`: the standalone Agent's command line
//! (site/content/docs/cli-reference.en.mdx).

mod admin;
mod agent;
mod app_server;
mod cli;
mod config;
mod daemon;
mod doctor;
mod exec;
mod exit;

#[cfg(feature = "tui")]
mod interactive;
mod maintenance;
mod mcp;
mod memory;
mod plugins;
mod providers;
mod remote;
mod roles;
mod sessions;
mod skills;
mod update;
#[cfg(feature = "tui")]
mod update_check;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command};
use crate::exit::SUCCESS;

fn main() -> ExitCode {
    // First, before any thread: a sandboxed command re-executes this
    // binary as the sandbox helper, which never returns from here.
    hanafubuki_agent::sandbox::helper_dispatch();
    hanafubuki_agent::startup_timings::begin();
    let cli = Cli::parse();
    hanafubuki_agent::startup_timings::mark("arguments");
    let global = &cli.global;
    if global.connect.is_some() && !matches!(&cli.command, None | Some(Command::Resume { .. })) {
        return crate::exit::Failure::usage(
            "--connect selects the server for the terminal interface and resume",
        )
        .report();
    }
    let result = match cli.command {
        #[cfg(not(feature = "tui"))]
        None | Some(Command::Resume { .. }) => Err(crate::exit::Failure::usage(
            "this installation is headless; connect a terminal client or run exec PROMPT",
        )),
        #[cfg(feature = "tui")]
        None => interactive::run(global, cli.prompt, None),
        #[cfg(feature = "tui")]
        Some(Command::Resume {
            session,
            prompt,
            last,
        }) => interactive::resume(global, session, prompt, last),
        Some(Command::ApplyPatch { patch }) => {
            return hanafubuki_agent_cli::patch_command::run(patch.into_iter())
        }
        Some(Command::Exec(args)) => exec::run(global, args),
        Some(Command::Config(command)) => config::run(global, command).map(|()| SUCCESS),
        Some(Command::Providers(command)) => providers::run(global, command).map(|()| SUCCESS),
        Some(Command::Mcp(command)) => mcp::run(global, command).map(|()| SUCCESS),
        Some(Command::Sessions(command)) => sessions::run(global, command).map(|()| SUCCESS),
        Some(Command::Skills(command)) => skills::run(global, command).map(|()| SUCCESS),
        Some(Command::Plugins(command)) => plugins::run(global, command).map(|()| SUCCESS),
        Some(Command::Memory(command)) => memory::run(global, command).map(|()| SUCCESS),
        Some(Command::Roles(command)) => roles::run(global, command).map(|()| SUCCESS),
        Some(Command::Sandbox(cli::SandboxCommand::Windows { action })) => {
            profile_grants(matches!(action, cli::GrantAction::Repair))
        }
        Some(Command::Doctor { online }) => doctor::run(global, online),
        Some(Command::Update { check, force }) => update::run(global, check, force),
        Some(Command::AppServer(args)) => app_server::run(global, args).map(|()| SUCCESS),
        Some(Command::Daemon(args)) => daemon::run(global, args).map(|()| SUCCESS),
        Some(Command::Remote(args)) => remote::run(global, args),
    };
    match result {
        Ok(code) => ExitCode::from(code),
        Err(failure) => failure.report(),
    }
}

fn profile_grants(repair: bool) -> Result<u8, exit::Failure> {
    let report =
        hanafubuki_agent::sandbox::windows_profile_grants(repair).map_err(exit::Failure::new)?;
    let action = if repair { "removed" } else { "matched" };
    println!(
        "{} paths {action}, {} for review, {} errors",
        report.matched.len(),
        report.review.len(),
        report.errors.len()
    );
    for path in report.matched {
        println!("{action}  {path}");
    }
    for path in report.review {
        println!("review   {path}");
    }
    for message in &report.errors {
        eprintln!("error    {message}");
    }
    if report.errors.is_empty() {
        Ok(SUCCESS)
    } else {
        Err(exit::Failure::new(
            "could not check or repair all profile grants",
        ))
    }
}

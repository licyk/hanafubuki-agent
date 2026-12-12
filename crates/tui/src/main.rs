//! A terminal-only installation can connect to an existing Agent server.
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use hanafubuki_agent_app_server_client::RemoteConfig;
use hanafubuki_agent_runtime::ContainedRuntime;
use hanafubuki_agent_session_types::AgentSessionId;
use hanafubuki_agent_tui::{TuiEvents, TuiOptions, TuiResume};

#[derive(Parser)]
#[command(version, about = "Connect the terminal interface to an Agent server")]
struct Args {
    /// Server WebSocket address. Reads its bearer token from HANAFUBUKI_REMOTE_TOKEN.
    #[arg(long, value_name = "URL")]
    connect: String,
    /// Open this server session.
    #[arg(long, conflicts_with = "last")]
    resume: Option<u64>,
    /// Open the last session on the server.
    #[arg(long)]
    last: bool,
    /// Start the session in this directory on the server.
    #[arg(short = 'C', long, value_name = "DIRECTORY")]
    cd: Option<PathBuf>,
    #[arg(short, long)]
    model: Option<String>,
    #[arg(long)]
    role: Option<String>,
    /// Read session instructions from a file in the server workspace.
    #[arg(long)]
    instructions_file: Option<String>,
    #[arg(long)]
    no_alt_screen: bool,
    /// First message.
    prompt: Option<String>,
}

fn main() -> ExitCode {
    hanafubuki_agent_foundation::startup_timings::begin();
    let args = Args::parse();
    hanafubuki_agent_foundation::startup_timings::mark("arguments");
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        eprintln!("the terminal interface needs a terminal");
        return ExitCode::from(2);
    }
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    let events = TuiEvents::new();
    let io = ContainedRuntime::start("terminal-io")?;
    let profile = RemoteConfig::default().for_endpoint(&args.connect, true);
    let client = events.client(profile.clone());
    let service = client.service();
    let backend = client.connect(&events, &io)?;
    let options = TuiOptions {
        prompt: args.prompt,
        model: args.model,
        role: args.role,
        instructions_file: args.instructions_file,
        directory: args
            .cd
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        workspace_roots: args.cd.into_iter().collect(),
        resume: args
            .resume
            .map(|id| TuiResume::Session(AgentSessionId::new(id)))
            .or(args.last.then_some(TuiResume::Last)),
        no_alt_screen: args.no_alt_screen,
        connection_profile: profile,
        endpoint: Some(args.connect),
        ..Default::default()
    };
    let result = hanafubuki_agent_tui::run(events, &io, backend, options);
    service.stop();
    result.map(|_| ())
}

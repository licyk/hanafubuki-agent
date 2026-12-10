fn main() -> std::process::ExitCode {
    hanafubuki_agent_cli::patch_command::run(std::env::args_os().skip(1))
}

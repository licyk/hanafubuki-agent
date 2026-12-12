//! The update prompt through the real binary on a pseudo-terminal, against
//! the fake release on loopback (`HANAFUBUKI_AGENT_TEST_RELEASE_URL`). The
//! binary is hard-linked out of `target/` (copied where it cannot be), where
//! it would be a build from a checkout, which is never prompted; the cache
//! is written before each launch with a fresh `checkedAtMs`, so no check
//! runs. The test is the terminal: it reads the screen with vt100 and
//! answers the cursor-position and device-attribute queries.
//! The same terminal fixture checks the session resume hint after TUI shutdown.
//!
//! Unix only: the released update installs a shell script that prints the
//! new version (as `tests/update.rs` does), and the pseudo-terminal is
//! portable-pty's Unix one. Debug builds only: a release build asks GitHub
//! whatever its environment says.
#![cfg(all(unix, debug_assertions, feature = "tui"))]

mod maintenance;
mod startup;

use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hanafubuki_agent::test_support::{assistant_events, configure_test_provider, FakeServer};
use hanafubuki_agent::{AgentConfig, AGENT_HOME_ENV};
use hanafubuki_agent_update::test_support::{FakeArchive, FakeAsset, FakeRelease, LATEST_PATH};
use hanafubuki_agent_update::{current_version, Version};
use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};

const BINARY: &str = env!("CARGO_BIN_EXE_hanafubuki-agent");
const DEADLINE: Duration = Duration::from_secs(120);
const ROWS: u16 = 30;
const COLUMNS: u16 = 120;
/// The interface's footer, once it is up.
const INTERFACE: &str = "fixture-model";
/// Only the prompt shows it.
const PROMPT_OPTION: &str = "Skip until next version";

/// The binary at `bin/hanafubuki-agent` in a directory of its own, its
/// home (with the fixture Provider and the cache), a fake release of
/// 99.0.0 and a fake model.
struct Installed {
    root: tempfile::TempDir,
    executable: PathBuf,
    release: FakeRelease,
    model: FakeServer,
    _model_runtime: tokio::runtime::Runtime,
}

impl Installed {
    fn new() -> Self {
        let root = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let executable = bin.join("hanafubuki-agent");
        if std::fs::hard_link(BINARY, &executable).is_err() {
            std::fs::copy(BINARY, &executable).unwrap();
        }
        let model_runtime = tokio::runtime::Runtime::new().unwrap();
        let answers = (0..4)
            .map(|_| (assistant_events("Done."), Duration::ZERO))
            .collect();
        let model = model_runtime.block_on(FakeServer::start(answers));
        let installed = Self {
            root,
            executable,
            release: FakeRelease::start(),
            model,
            _model_runtime: model_runtime,
        };
        let home = installed.home();
        std::fs::create_dir_all(installed.root.path().join("project/.git")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("config.toml"), "disabledPlugins = [\"titles\"]\n").unwrap();
        configure_test_provider(&AgentConfig::new(&home), &installed.model.base_url, None);
        installed.cache(&format!(
            r#"{{"latestVersion": "99.0.0", "checkedAtMs": {}}}"#,
            now_ms()
        ));
        installed
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    fn cache(&self, text: &str) {
        std::fs::write(self.home().join("update-check.json"), text).unwrap();
    }

    fn cache_text(&self) -> String {
        std::fs::read_to_string(self.home().join("update-check.json")).unwrap_or_default()
    }

    /// Publishes 99.0.0, its archive holding a script that reports it.
    fn publish(&self) {
        let latest = Version::new(99, 0, 0);
        let script = format!("#!/bin/sh\necho 'hanafubuki-agent {latest}'\n");
        let archive = FakeArchive::release(&latest, script).bytes();
        self.release.publish(
            "v99.0.0",
            &[FakeAsset::new(&FakeArchive::name(&latest), archive)],
        );
    }

    /// `program` (the installed copy unless said) started on a terminal of
    /// its own.
    fn launch(&self, program: &Path, arguments: &[&str], environment: &[(&str, &str)]) -> Term {
        self.launch_at(
            program,
            arguments,
            environment,
            &self.root.path().join("project"),
        )
    }

    fn launch_at(
        &self,
        program: &Path,
        arguments: &[&str],
        environment: &[(&str, &str)],
        cwd: &Path,
    ) -> Term {
        let mut command = CommandBuilder::new(program);
        command.args(arguments);
        command.cwd(cwd);
        command.env(AGENT_HOME_ENV, self.home());
        command.env("HANAFUBUKI_AGENT_TEST_RELEASE_URL", self.release.api_url());
        command.env("TERM", "xterm-256color");
        for variable in [
            "GITHUB_TOKEN",
            "HANAFUBUKI_AGENT_NO_UPDATE_CHECK",
            "TMUX",
            "TMUX_PANE",
            "SSH_CONNECTION",
            "SSH_TTY",
            "TERM_PROGRAM",
            "ZELLIJ",
            "ZELLIJ_SESSION_NAME",
            "ZELLIJ_VERSION",
        ] {
            command.env_remove(variable);
        }
        for (key, value) in environment {
            command.env(key, value);
        }
        Term::spawn(command)
    }

    /// The data directory's lock file, which only an Agent's start makes.
    fn agent_started(&self) -> bool {
        self.home().join(".lock").exists()
    }

    fn requests(&self) -> Vec<String> {
        self.release
            .requests()
            .into_iter()
            .map(|request| request.path)
            .collect()
    }
}

/// A pseudo-terminal running one process, its screen kept by vt100.
struct Term {
    child: Box<dyn Child + Send + Sync>,
    input: Arc<Mutex<Box<dyn Write + Send>>>,
    screen: Arc<Mutex<Screen>>,
    reader: JoinHandle<()>,
}

struct Screen {
    parser: vt100::Parser,
    /// Every byte the process wrote.
    written: Vec<u8>,
}

impl Term {
    fn spawn(command: CommandBuilder) -> Self {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: ROWS,
                cols: COLUMNS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let interleave = command.get_env("SSH_CONNECTION") == Some("probe-input".as_ref());
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let input = Arc::new(Mutex::new(pair.master.take_writer().unwrap()));
        let screen = Arc::new(Mutex::new(Screen {
            parser: vt100::Parser::new(ROWS, COLUMNS, 0),
            written: Vec::new(),
        }));
        let output = pair.master.try_clone_reader().unwrap();
        let reader = {
            let (input, screen) = (input.clone(), screen.clone());
            // The master stays open while the reader runs.
            let master = pair.master;
            std::thread::spawn(move || {
                let _master = master;
                answer_the_terminal(output, &input, &screen, interleave);
            })
        };
        Self {
            child,
            input,
            screen,
            reader,
        }
    }

    fn send(&self, bytes: &str) {
        let mut input = self.input.lock().unwrap();
        input.write_all(bytes.as_bytes()).unwrap();
        input.flush().unwrap();
    }

    fn submit(&self, text: &str) {
        // A sender-side pause cannot separate events if the child reads them late.
        // Explicit paste boundaries keep Enter a submission even in one read.
        self.send(&format!("\x1b[200~{text}\x1b[201~\r"));
    }

    fn contents(&self) -> String {
        self.screen.lock().unwrap().parser.screen().contents()
    }

    fn written(&self) -> String {
        String::from_utf8_lossy(&self.screen.lock().unwrap().written).into_owned()
    }

    fn wait_for(&self, text: &str) {
        self.wait_for_screen(text, |screen| screen.contains(text));
    }

    fn close_to_composer(&self, overlay_text: &str) {
        self.send("\x1b");
        // The transcript can show "Done." even while the overlay still owns input.
        self.wait_for_screen("the composer after closing the overlay", |screen| {
            !screen.contains(overlay_text) && screen.contains("? for shortcuts")
        });
    }

    fn wait_for_screen(&self, description: &str, matches: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + DEADLINE;
        loop {
            let screen = self.contents();
            if matches(&screen) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "waited in vain for {description:?}:\n{screen}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The exit code, once the process ended.
    fn exit_code(&mut self) -> u32 {
        let deadline = Instant::now() + DEADLINE;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                // What the process printed last reaches the screen: the
                // reader ends at the terminal's end of output.
                while !self.reader.is_finished() {
                    assert!(Instant::now() < deadline, "the output never ended");
                    std::thread::sleep(Duration::from_millis(20));
                }
                return status.exit_code();
            }
            assert!(
                Instant::now() < deadline,
                "still running:\n{}",
                self.contents()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn is_running(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        if self.is_running() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Reads the process's output into the screen, answering the queries a
/// terminal answers: the cursor's position and the device attributes.
fn answer_the_terminal(
    mut output: Box<dyn Read + Send>,
    input: &Mutex<Box<dyn Write + Send>>,
    screen: &Mutex<Screen>,
    interleave: bool,
) {
    let mut buffer = [0u8; 8192];
    let (mut positions, mut attributes, mut identifications) = (0, 0, 0);
    // A Linux master reads EIO once the process has ended.
    while let Ok(read) = output.read(&mut buffer) {
        if read == 0 {
            break;
        }
        let mut screen = screen.lock().unwrap();
        screen.parser.process(&buffer[..read]);
        screen.written.extend_from_slice(&buffer[..read]);
        let mut answers = String::new();
        let asked = occurrences(&screen.written, b"\x1b[>c");
        while identifications < asked {
            if interleave {
                answers.push_str("中\x1b[?1;2c\x1b[200~文\x1b[201~\x1b[>1;95;0c");
            } else {
                answers.push_str("\x1b[?62c\x1b[>0;1;0c");
            }
            identifications += 1;
        }
        let asked = occurrences(&screen.written, b"\x1b[6n");
        while positions < asked {
            if interleave {
                answers.push_str("\x1b[200~输入\x1b[201~");
            }
            let (row, column) = screen.parser.screen().cursor_position();
            answers.push_str(&format!("\x1b[{};{}R", row + 1, column + 1));
            positions += 1;
        }
        let asked = occurrences(&screen.written, b"\x1b[c");
        while attributes < asked {
            answers.push_str("\x1b[?62c");
            attributes += 1;
        }
        if !answers.is_empty() {
            let mut input = input.lock().unwrap();
            let _ = input.write_all(answers.as_bytes());
            let _ = input.flush();
        }
    }
}

fn occurrences(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .filter(|window| *window == needle)
        .count()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// The file at `path` is the one `BINARY` is (or its copy, unchanged):
/// the updater never writes into an executable, only renames over it.
fn unchanged(path: &Path) -> (u64, u64, i64) {
    let metadata = std::fs::metadata(path).unwrap();
    (metadata.ino(), metadata.len(), metadata.mtime())
}

fn heading() -> String {
    format!("Update available · {} → 99.0.0", current_version())
}

#[test]
fn a_manual_check_of_a_fresh_cache_is_prompted_at_the_next_launch() {
    let installed = Installed::new();
    installed.publish();
    installed.cache(&format!(
        r#"{{"latestVersion":"{}","checkedAtMs":{}}}"#,
        current_version(),
        now_ms()
    ));
    let mut check = installed.launch(&installed.executable, &["update", "--check"], &[]);
    assert_eq!(check.exit_code(), 0, "{}", check.contents());
    assert!(installed.cache_text().contains("99.0.0"));
    assert_eq!(installed.requests(), [LATEST_PATH]);

    let mut term = installed.launch(&installed.executable, &[], &[]);
    term.wait_for(&heading());
    term.send("2");
    term.wait_for("Update available: 99.0.0");
    let screen = term.contents();
    let notice = screen
        .lines()
        .find(|line| line.contains("Update available:"))
        .unwrap();
    assert!(notice.starts_with('│') && notice.ends_with('│'), "{screen}");
    assert_eq!(installed.requests(), [LATEST_PATH]);
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0);
}

#[test]
fn update_now_installs_the_release_and_ends_without_starting_the_agent() {
    let installed = Installed::new();
    installed.publish();
    let mut term = installed.launch(&installed.executable, &[], &[]);
    term.wait_for(&heading());
    let prompt = term.contents();
    for line in [
        "  Release notes: https://github.com/licyk/hanafubuki-agent/releases/tag/v99.0.0",
        "› 1. Update now (downloads 99.0.0 and replaces this executable)",
        "  2. Skip",
        "  3. Skip until next version",
        "  enter continue · esc skip",
    ] {
        assert!(
            prompt.lines().any(|row| row == line),
            "{line:?} in:\n{prompt}"
        );
    }

    term.send("1");
    assert_eq!(term.exit_code(), 0, "{}", term.contents());
    let screen = term.contents();
    assert!(!screen.contains(PROMPT_OPTION), "{screen}");
    assert!(
        screen.contains(&format!(
            "Updating hanafubuki-agent {} → 99.0.0 at",
            current_version()
        )),
        "{screen}"
    );
    assert!(screen.contains("Updated to 99.0.0."), "{screen}");
    let reported = std::process::Command::new(&installed.executable)
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&reported.stdout),
        "hanafubuki-agent 99.0.0\n"
    );
    assert!(!installed.agent_started());
    // The fresh lookup and the archive; no check (the cache is fresh).
    let requests = installed.requests();
    assert_eq!(requests[0], LATEST_PATH, "{requests:?}");
    assert_eq!(requests.len(), 2, "{requests:?}");
    // `update` leaves the cache: its 99.0.0 is the installed version now.
    assert!(!installed.cache_text().contains("dismissedVersion"));
}

#[test]
fn a_failed_update_ends_with_1_and_leaves_the_executable() {
    let installed = Installed::new();
    let latest = Version::new(99, 0, 0);
    let name = FakeArchive::name(&latest);
    let archive = FakeArchive::release(&latest, "unused").bytes();
    installed.release.publish(
        "v99.0.0",
        &[FakeAsset::new(&name, archive).with_digest(&format!("sha256:{}", "0".repeat(64)))],
    );
    let before = unchanged(&installed.executable);
    let mut term = installed.launch(&installed.executable, &[], &[]);
    term.wait_for(&heading());
    term.send("\r");
    assert_eq!(term.exit_code(), 1, "{}", term.contents());
    let screen = term.contents();
    let error = format!(
        "error: the download of {name} does not match its SHA-256 digest; nothing was \
         changed. Try again."
    );
    assert!(
        screen
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains(&error),
        "{screen}"
    );
    assert_eq!(unchanged(&installed.executable), before);
    assert!(!installed.agent_started());
}

/// What was typed before the prompt appeared (an Enter that would choose
/// "Update now") is dropped; Esc skips into the interface, on `resume`
/// too, and the prompt comes again at the next launch.
#[test]
fn keys_typed_early_are_dropped_and_esc_starts_the_interface() {
    let installed = Installed::new();
    installed.publish();
    let mut term = installed.launch(&installed.executable, &["resume", "--last"], &[]);
    term.send("1\r");
    term.wait_for(&heading());
    std::thread::sleep(Duration::from_millis(500));
    assert!(term.is_running());
    assert!(
        term.contents().contains(PROMPT_OPTION),
        "{}",
        term.contents()
    );

    term.send("\x1b");
    term.wait_for(INTERFACE);
    assert!(!term.contents().contains(PROMPT_OPTION));
    assert!(
        installed.requests().is_empty(),
        "{:?}",
        installed.requests()
    );
    let before = installed.cache_text();
    drop(term);

    let term = installed.launch(&installed.executable, &[], &[]);
    term.wait_for(&heading());
    assert_eq!(installed.cache_text(), before);
}

/// "Skip until next version" is written to the cache, the interface
/// starts, and the next launch goes straight to it.
#[test]
fn skip_until_next_version_is_kept_and_the_next_launch_does_not_prompt() {
    let installed = Installed::new();
    let term = installed.launch(&installed.executable, &[], &[]);
    term.wait_for(&heading());
    term.send("3");
    term.wait_for(INTERFACE);
    assert!(
        installed
            .cache_text()
            .contains(r#""dismissedVersion": "99.0.0""#),
        "{}",
        installed.cache_text()
    );
    drop(term);

    let term = installed.launch(&installed.executable, &[], &[]);
    term.wait_for(INTERFACE);
    assert!(!term.written().contains(PROMPT_OPTION));
}

/// No prompt with a prompt argument, with the check turned off by the
/// variable or the setting, or from a build in a checkout's `target/`.
#[test]
fn no_prompt_with_a_prompt_argument_the_check_off_or_a_checkout_build() {
    let installed = Installed::new();
    let executable = installed.executable.clone();
    let not_prompted = |term: Term| {
        term.wait_for(INTERFACE);
        assert!(
            !term.written().contains(PROMPT_OPTION),
            "{}",
            term.contents()
        );
    };
    not_prompted(installed.launch(&executable, &["Say done."], &[]));
    let off = [("HANAFUBUKI_AGENT_NO_UPDATE_CHECK", "1")];
    not_prompted(installed.launch(&executable, &[], &off));
    not_prompted(installed.launch(Path::new(BINARY), &[], &[]));

    let config = installed.home().join("config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[tui]\ncheckForUpdates = false\n");
    std::fs::write(&config, text).unwrap();
    not_prompted(installed.launch(&executable, &[], &[]));
}

/// Two instances launched at once both prompt; the second "Update now",
/// after the first's, finds the installed executable at the release and
/// says so.
#[test]
fn two_instances_prompt_and_the_second_update_finds_it_done() {
    let installed = Installed::new();
    installed.publish();
    let mut first = installed.launch(&installed.executable, &[], &[]);
    let mut second = installed.launch(&installed.executable, &[], &[]);
    first.wait_for(&heading());
    second.wait_for(&heading());

    first.send("1");
    assert_eq!(first.exit_code(), 0, "{}", first.contents());
    assert!(first.contents().contains("Updated to 99.0.0."));
    second.send("1");
    assert_eq!(second.exit_code(), 0, "{}", second.contents());
    let screen = second.contents();
    assert!(
        screen.contains("is already 99.0.0 (another process updated it)."),
        "{screen}"
    );
    assert!(!installed.agent_started());
}

#[test]
fn exiting_the_interface_prints_a_working_resume_command_after_terminal_restoration() {
    let installed = Installed::new();
    let home = installed.home();
    let home = home.to_str().unwrap();
    for scrollback in [false, true] {
        let mut arguments = vec![
            "-c",
            "tui.alternateScreen=always",
            "--data-dir",
            home,
            "Say done.",
        ];
        if scrollback {
            arguments.insert(0, "--no-alt-screen");
        }
        let mut term = installed.launch(Path::new(BINARY), &arguments, &[]);
        term.wait_for("Done.");
        if scrollback {
            term.send("\x03");
            term.wait_for("again to quit");
            term.send("\x03");
        } else {
            term.submit("/quit");
        }
        assert_eq!(term.exit_code(), 0, "{}", term.contents());
        let written = term.written();
        let hint = written
            .rfind("To continue this session, run:")
            .expect(&written);
        if !scrollback {
            let restored = written.rfind("\x1b[?1049l").expect(&written);
            assert!(restored < hint, "{written}");
        }
        let command = written[hint..].lines().nth(1).unwrap().trim();
        let id = command
            .strip_prefix("hanafubuki-agent resume ")
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap();
        assert!(id.parse::<u64>().is_ok(), "{command}");
        assert!(
            command.contains(&format!("--data-dir '{home}'")),
            "{command}"
        );
        assert!(!written.contains("Any running work continues"));

        let mut resumed =
            installed.launch(Path::new(BINARY), &["resume", id, "--data-dir", home], &[]);
        resumed.wait_for("Done.");
        resumed.submit("/exit");
        assert_eq!(resumed.exit_code(), 0, "{}", resumed.contents());
        assert!(resumed
            .written()
            .contains(&format!("hanafubuki-agent resume {id}")));
    }
}

fn session_in_another_directory() -> (Installed, PathBuf) {
    let installed = Installed::new();
    let project = installed.root.path().join("project");
    let other = installed.root.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let created = std::process::Command::new(BINARY)
        .env(AGENT_HOME_ENV, installed.home())
        .current_dir(project)
        .args(["exec", "Remember the directory."])
        .output()
        .unwrap();
    assert!(created.status.success(), "{created:?}");
    (installed, other)
}

fn check_restored_conversation(mut term: Term) {
    term.wait_for_screen("the restored conversation", |screen| {
        screen.contains("Remember the directory.") && screen.contains("Done.")
    });
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0, "{}", term.contents());
}

#[test]
fn a_directory_choice_during_resume_keeps_the_transcript() {
    let (installed, other) = session_in_another_directory();
    for key in ["\x1b", "1", "\r"] {
        let term = installed.launch_at(Path::new(BINARY), &["resume", "--last"], &[], &other);
        term.wait_for("Resume in which directory?");
        term.send(key);
        check_restored_conversation(term);
    }
}

#[test]
fn a_configured_directory_during_resume_skips_the_prompt_and_keeps_the_transcript() {
    let (installed, other) = session_in_another_directory();
    let term = installed.launch_at(
        Path::new(BINARY),
        &["-c", "tui.resumeCwd=current", "resume", "--last"],
        &[],
        &other,
    );
    check_restored_conversation(term);
}

#[test]
fn exiting_without_an_open_session_does_not_offer_a_stale_resume_command() {
    let installed = Installed::new();
    let mut empty = installed.launch(
        Path::new(BINARY),
        &["-c", "tui.alternateScreen=always"],
        &[],
    );
    empty.wait_for(INTERFACE);
    empty.submit("/quit");
    assert_eq!(empty.exit_code(), 0, "{}", empty.contents());
    assert!(!empty.written().contains("To continue this session"));

    let mut cleared = installed.launch(
        Path::new(BINARY),
        &["-c", "tui.alternateScreen=always", "Say done."],
        &[],
    );
    cleared.wait_for("Done.");
    // The answer can render before the turn ends; /new is disabled until then.
    let deadline = Instant::now() + DEADLINE;
    while cleared.contents().contains("esc to interrupt") {
        assert!(Instant::now() < deadline, "{}", cleared.contents());
        std::thread::sleep(Duration::from_millis(50));
    }
    cleared.submit("/new");
    let deadline = Instant::now() + DEADLINE;
    while cleared.contents().contains("Done.") {
        assert!(Instant::now() < deadline, "{}", cleared.contents());
        std::thread::sleep(Duration::from_millis(50));
    }
    cleared.submit("/quit");
    assert_eq!(cleared.exit_code(), 0, "{}", cleared.contents());
    assert!(!cleared.written().contains("To continue this session"));
}

impl Drop for Installed {
    fn drop(&mut self) {
        if self.agent_started() {
            let _ = std::process::Command::new(BINARY)
                .env(AGENT_HOME_ENV, self.home())
                .args(["daemon", "stop"])
                .output();
        }
    }
}

#[test]
fn killing_the_terminal_leaves_the_same_daemon_and_session_available() {
    let host = Installed::new();
    let mut term = host.launch(Path::new(BINARY), &["Say done."], &[]);
    term.wait_for("Done.");
    let status = || {
        let out = std::process::Command::new(BINARY)
            .env(AGENT_HOME_ENV, host.home())
            .args(["daemon", "status"])
            .output()
            .unwrap();
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        text.split("(pid ")
            .nth(1)
            .unwrap()
            .trim_end()
            .trim_end_matches(')')
            .parse::<u32>()
            .unwrap()
    };
    let server = status();
    assert_ne!(Some(server), term.child.process_id());
    term.child.kill().unwrap();
    term.child.wait().unwrap();
    assert_eq!(status(), server);
    let mut resumed = host.launch(Path::new(BINARY), &["resume", "--last"], &[]);
    resumed.wait_for("Done.");
    resumed.submit("/quit");
    assert_eq!(resumed.exit_code(), 0);
    assert_eq!(status(), server);
}

#[test]
fn remote_launch_runs_without_a_local_core_and_resumes_on_the_same_endpoint() {
    use std::io::BufRead;
    let host = Installed::new();
    let providers = host.home().join("providers.toml");
    let provider = "http://provider.invalid/v1";
    let text = std::fs::read_to_string(&providers).unwrap();
    assert!(text.contains(&host.model.base_url));
    std::fs::write(providers, text.replace(&host.model.base_url, provider)).unwrap();
    let system_proxy = host.model.base_url.trim_end_matches("/v1");
    let manual = host._model_runtime.block_on(FakeServer::start(vec![(
        assistant_events("Manual route confirmed."),
        Duration::ZERO,
    )]));
    let client = tempfile::tempdir().unwrap();
    let desktop = host.root.path().join("server-desktop");
    std::fs::create_dir_all(&desktop).unwrap();
    let mut command = std::process::Command::new(BINARY);
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "REQUEST_METHOD",
    ] {
        command.env_remove(key).env_remove(key.to_ascii_lowercase());
    }
    if cfg!(target_os = "linux") {
        std::fs::write(
            desktop.join("kioslaverc"),
            format!("[Proxy Settings]\nProxyType=1\nhttpProxy={system_proxy}\n"),
        )
        .unwrap();
        command
            .env("XDG_CONFIG_HOME", &desktop)
            .env("GSETTINGS_BACKEND", "memory");
    } else {
        command.env("HTTP_PROXY", system_proxy);
    }
    let mut server = command
        .env(AGENT_HOME_ENV, host.home())
        .env("TEST_TUI_TOKEN", "peer-test-token")
        .args([
            "app-server",
            "--transport",
            "websocket",
            "--bind",
            "127.0.0.1:0",
            "--token-env",
            "TEST_TUI_TOKEN",
        ])
        .current_dir(host.root.path().join("project"))
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let stderr = server.stderr.take().unwrap();
    let mut server = Server(server);
    let endpoint = std::io::BufReader::new(stderr)
        .lines()
        .map(Result::unwrap)
        .find_map(|line| {
            line.strip_prefix("app-server listening on ")
                .map(str::to_string)
        })
        .unwrap();
    let client_home = client.path().to_str().unwrap();
    let env = [
        (AGENT_HOME_ENV, client_home),
        ("HTTP_PROXY", "http://127.0.0.1:9"),
        ("HANAFUBUKI_REMOTE_TOKEN", "peer-test-token"),
    ];
    let mut first = host.launch_at(
        Path::new(BINARY),
        &["--connect", &endpoint, "Say done."],
        &env,
        client.path(),
    );
    first.wait_for_screen("the first answer and an idle composer", |screen| {
        screen.contains("Done.") && !screen.contains("esc to interrupt")
    });
    assert!(host.model.requests().iter().any(|request| {
        request.method == "POST" && request.path == format!("{provider}/responses")
    }));
    first.submit("/config network");
    first.wait_for("› Proxy mode");
    first.send("\r");
    first.wait_for("2. Manual proxy");
    let row = first
        .contents()
        .lines()
        .position(|line| line.contains("2. Manual proxy"))
        .unwrap()
        + 1;
    for _ in 0..2 {
        first.send(&format!("\x1b[<0;12;{row}M\x1b[<0;12;{row}m"));
    }
    first.wait_for("enter save");
    first.send("\x1b");
    first.wait_for("esc close");
    assert!(!std::fs::read_to_string(host.home().join("config.toml"))
        .unwrap()
        .contains("proxyMode"));
    first.send("\x1b[A");
    first.wait_for("› Proxy mode");
    first.send("\r");
    first.wait_for("2. Manual proxy");
    first.send("2");
    first.wait_for("enter save");
    first.submit(manual.base_url.trim_end_matches("/v1"));
    first.wait_for("Saved");
    let saved = std::fs::read_to_string(host.home().join("config.toml")).unwrap();
    assert!(
        saved.contains("proxyMode = \"manual\"")
            && saved.contains(manual.base_url.trim_end_matches("/v1"))
    );
    first.close_to_composer("Manual proxy address");
    first.submit("Confirm the route");
    first.wait_for("Manual route confirmed.");
    assert!(manual.requests().iter().any(|request| {
        request.method == "POST"
            && request.path == format!("{provider}/responses")
            && String::from_utf8_lossy(&request.body).contains("Confirm the route")
    }));
    first.submit("/tui");
    first.wait_for("Group tool calls");
    first.send(&"\x1b[B".repeat(5));
    first.wait_for("› Group tool calls");
    first.send("\r");
    first.wait_for("Saved");
    assert!(std::fs::read_to_string(host.home().join("config.toml"))
        .unwrap()
        .contains("groupToolCalls = true"));
    assert!(!client.path().join("config.toml").exists());
    first.close_to_composer("Group tool calls");
    first.submit("/quit");
    assert_eq!(first.exit_code(), 0);
    assert!(first.written().contains("--connect 'ws://"));
    assert!(!first.written().contains("peer-test-token"));
    let mut resumed = host.launch_at(
        Path::new(BINARY),
        &["resume", "--last", "--connect", &endpoint],
        &env,
        client.path(),
    );
    resumed.wait_for("Manual route confirmed.");
    resumed.submit("/tui");
    resumed.wait_for("Group tool calls");
    assert!(
        resumed
            .contents()
            .lines()
            .any(|line| line.contains("Group tool calls") && line.contains("[x] On")),
        "{}",
        resumed.contents()
    );
    resumed.close_to_composer("Group tool calls");
    resumed.submit("/status");
    resumed.wait_for("Overview");
    resumed.send("\t");
    resumed.wait_for("Permissions:");
    resumed.close_to_composer("Permissions:");
    resumed.submit("/context");
    resumed.wait_for("Composition");
    resumed.close_to_composer("Composition");
    resumed.submit("/maintenance");
    resumed.wait_for("Run diagnostics (doctor)");
    assert!(resumed.contents().contains("Remote server"));
    resumed.send("\x1b[B\x1b[B\r");
    resumed.wait_for("passed ·");
    resumed.send("\x1b[F");
    resumed.wait_for("use doctor --online");
    assert!(!resumed.contents().contains("esc close"));
    assert!(resumed
        .written()
        .contains(&host.root.path().display().to_string()));
    let output = resumed
        .contents()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(output.contains("held by the running Agent"), "{output}");
    resumed.send("\x1b");
    resumed.wait_for("Run diagnostics (doctor)");
    resumed.send("\x1b");
    // The breadcrumb already names the maintenance page while its picker is open.
    // A sibling setting appears only after Esc has returned to the Advanced list.
    resumed.wait_for("Configuration layers");
    resumed.close_to_composer("Configuration layers");
    let server_workspace = host.root.path().join("project/remote-work");
    std::fs::create_dir(&server_workspace).unwrap();
    resumed.submit("/cd remote-work");
    resumed.wait_for("Working directory changed to");
    resumed.close_to_composer("Working directory changed to");
    resumed.submit("/export transcript.md");
    resumed.wait_for("Saved the conversation to");
    resumed.close_to_composer("Saved the conversation to");
    let exported = std::fs::read_to_string(server_workspace.join("transcript.md")).unwrap();
    assert!(exported.contains("Done."));
    assert!(!client.path().join("transcript.md").exists());
    resumed.submit("/quit");
    assert_eq!(resumed.exit_code(), 0);
    for path in [".lock", "history", "tui-state.json"] {
        assert!(!client.path().join(path).exists(), "{path}");
    }
    host._model_runtime.block_on(async {
        use hanafubuki_agent_app_server_client::{RemoteAgentService, RemoteConfig};
        let admin = RemoteAgentService::rejecting(
            RemoteConfig {
                url: endpoint,
                token: Some("peer-test-token".into()),
                ..Default::default()
            },
            Default::default(),
        );
        admin.connect().await.unwrap();
        admin.shutdown().await.unwrap();
    });
    let deadline = Instant::now() + DEADLINE;
    while server.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "server did not finish draining");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(server.0.wait().unwrap().success());
}

//! Process supervisor for v2 local HTTP/WS extensions (`node`, `bun`,
//! `python`, `binary`, `command`). Owns every process through `ExecutorManager`,
//! streams `stdout` + `stderr` into `LogBuffer`, probes `/health`, applies
//! `RestartPolicy` backoff on unexpected exit, and supports hot settings updates
//! without restarting the process.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hanafubuki_agent_foundation::background_worker::spawn_contained_thread;
use hanafubuki_agent_foundation::module_faults::FaultOwner;
use hanafubuki_agent_host::{RestartPolicy, RestartWindow};
use hanafubuki_agent_packages::{
    GuestExitCause, GuestExitReport, GuestState, GuestStatus, PackageRuntime,
};
use hanafubuki_agent_process::executor::manager::{
    dispose_reserved_executor, release_executor_reservation, reserve_executor_id,
    start_reserved_pipe_executor, terminate_reserved_executor, wait_reserved_executor,
    ReservedExecutorReceipt,
};
use hanafubuki_agent_process::executor::{ExecutorIoMode, ExecutorStartRequest};
use hanafubuki_agent_process::ownership::ProcessOwnerId;
use parking_lot::Mutex;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

use super::client::ExtensionClient;
use super::launch::prepare_http_launch;
use super::logs::LogBuffer;
use crate::host_bridge::HostBridgeServer;
use crate::package::GuestPackage;
use crate::spawn::SpawnContext;

static NEXT_HTTP_PROC: AtomicU64 = AtomicU64::new(1);

const STARTUP_HEALTH_TIMEOUT: Duration = Duration::from_secs(20);
const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(75);
const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);
const STATUS_TAIL_BYTES: usize = 16 * 1024;

struct RunningProcess {
    receipt: ReservedExecutorReceipt,
    process_id: u32,
    client: ExtensionClient,
    watcher: JoinHandle<()>,
}

struct ExtensionEntry {
    package: GuestPackage,
    revision: u64,
    identity: String,
    state: GuestState,
    error: Option<String>,
    last_exit: Option<GuestExitReport>,
    logs: Arc<LogBuffer>,
    running: Option<RunningProcess>,
    restarts_made: usize,
    window: RestartWindow,
    epoch: u64,
    issues: Vec<String>,
}

impl ExtensionEntry {
    fn new(package: GuestPackage, revision: u64) -> Self {
        let identity = launch_identity(&package, revision);
        Self {
            package,
            revision,
            identity,
            state: GuestState::Stopped,
            error: None,
            last_exit: None,
            logs: Arc::new(LogBuffer::default()),
            running: None,
            restarts_made: 0,
            window: RestartWindow::default(),
            epoch: 0,
            issues: Vec::new(),
        }
    }

    fn status(&self) -> GuestStatus {
        GuestStatus {
            state: self.state,
            error: self.error.clone(),
            last_exit: self.last_exit.clone(),
            stderr_tail: self.logs.tail(STATUS_TAIL_BYTES),
            restarts: self.restarts_made,
            process_id: self.running.as_ref().map(|proc| proc.process_id),
            issues: self.issues.clone(),
        }
    }
}

/// Callback invoked when an HTTP extension stops or restarts so its dynamic
/// contributions can be withdrawn immediately.
pub(crate) type OnStopCallback = Arc<dyn Fn(&str) + Send + Sync>;

pub(crate) struct ExtensionSupervisor {
    context: Arc<SpawnContext>,
    policy: RestartPolicy,
    entries: Mutex<BTreeMap<String, ExtensionEntry>>,
    bridge: Mutex<Option<Arc<HostBridgeServer>>>,
    on_stop: Mutex<Option<OnStopCallback>>,
    changes: watch::Sender<u64>,
    reconciling: tokio::sync::Mutex<()>,
}

impl ExtensionSupervisor {
    pub(crate) fn new(
        context: Arc<SpawnContext>,
        policy: RestartPolicy,
        changes: watch::Sender<u64>,
    ) -> Arc<Self> {
        Arc::new(Self {
            context,
            policy,
            entries: Mutex::new(BTreeMap::new()),
            bridge: Mutex::new(None),
            on_stop: Mutex::new(None),
            changes,
            reconciling: tokio::sync::Mutex::new(()),
        })
    }

    pub(crate) fn set_bridge(&self, bridge: Option<Arc<HostBridgeServer>>) {
        *self.bridge.lock() = bridge;
    }

    #[allow(dead_code, reason = "wired in phase 2 dynamic contribution withdrawal")]
    pub(crate) fn set_on_stop(&self, callback: Option<OnStopCallback>) {
        *self.on_stop.lock() = callback;
    }

    pub(crate) fn status(&self, id: &str) -> Option<GuestStatus> {
        self.entries.lock().get(id).map(ExtensionEntry::status)
    }

    pub(crate) fn logs(&self, id: &str) -> Option<String> {
        self.entries
            .lock()
            .get(id)
            .map(|entry| entry.logs.snapshot())
    }

    pub(crate) fn subscribe_logs(&self, id: &str) -> Option<broadcast::Receiver<String>> {
        self.entries
            .lock()
            .get(id)
            .map(|entry| entry.logs.subscribe())
    }

    #[allow(dead_code, reason = "wired in phase 2 dynamic contribution dispatch")]
    pub(crate) fn client(&self, id: &str) -> Option<ExtensionClient> {
        self.entries
            .lock()
            .get(id)
            .filter(|entry| entry.state == GuestState::Running)
            .and_then(|entry| entry.running.as_ref().map(|proc| proc.client.clone()))
    }

    #[allow(dead_code, reason = "wired in phase 2 dynamic contribution dispatch")]
    pub(crate) fn is_running(&self, id: &str) -> bool {
        self.entries
            .lock()
            .get(id)
            .is_some_and(|entry| entry.state == GuestState::Running)
    }

    #[allow(dead_code, reason = "wired in phase 2 dynamic contribution validation")]
    pub(crate) fn set_issues(&self, id: &str, issues: Vec<String>) {
        if let Some(entry) = self.entries.lock().get_mut(id) {
            entry.issues = issues;
        }
        self.changed();
    }

    /// Reconciles the running HTTP extensions against `packages`.
    pub(crate) async fn reconcile(self: &Arc<Self>, packages: Vec<(GuestPackage, u64)>) {
        let _guard = self.reconciling.lock().await;
        let http_packages: BTreeMap<String, (GuestPackage, u64)> = packages
            .into_iter()
            .filter(|(pkg, _)| matches!(pkg.runtime, Some(PackageRuntime::Http(_))))
            .map(|(pkg, rev)| (pkg.id.key(), (pkg, rev)))
            .collect();

        let mut to_stop = Vec::new();
        let mut to_start = Vec::new();
        let mut settings_updates = Vec::new();
        let bridge = self.bridge.lock().clone();

        {
            let mut entries = self.entries.lock();
            let gone: Vec<String> = entries
                .keys()
                .filter(|id| !http_packages.contains_key(*id))
                .cloned()
                .collect();
            for id in gone {
                if let Some(mut entry) = entries.remove(&id) {
                    if let Some(proc) = entry.running.take() {
                        to_stop.push((id, proc));
                    }
                }
            }

            for (id, (pkg, rev)) in http_packages {
                let new_identity = launch_identity(&pkg, rev);
                let should_run = pkg.enabled && bridge.is_some();
                let entry = entries
                    .entry(id.clone())
                    .or_insert_with(|| ExtensionEntry::new(pkg.clone(), rev));
                let identity_changed = entry.identity != new_identity;
                let settings_changed = entry.package.settings != pkg.settings;
                entry.package = pkg.clone();
                entry.revision = rev;
                entry.identity = new_identity;

                if !should_run {
                    entry.epoch += 1;
                    entry.state = GuestState::Stopped;
                    entry.error = None;
                    if let Some(proc) = entry.running.take() {
                        to_stop.push((id, proc));
                    }
                    continue;
                }

                if entry.running.is_some() && !identity_changed {
                    if settings_changed {
                        settings_updates.push((id, pkg.settings.clone()));
                    }
                    continue;
                }

                entry.epoch += 1;
                entry.window.clear();
                entry.restarts_made = 0;
                if let Some(proc) = entry.running.take() {
                    to_stop.push((id.clone(), proc));
                }
                to_start.push((id, entry.epoch));
            }
        }

        for (id, proc) in to_stop {
            self.stop_process(&id, proc).await;
        }
        if let Some(bridge) = &bridge {
            for (id, settings) in settings_updates {
                bridge.update_settings(&id, settings);
            }
        }
        for (id, epoch) in to_start {
            self.start_extension(&id, epoch).await;
        }
        self.changed();
    }

    /// Retries a failed HTTP extension with a fresh restart window.
    pub(crate) async fn retry(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let epoch = {
            let mut entries = self.entries.lock();
            let Some(entry) = entries.get_mut(id) else {
                return Err(format!("plugin `{id}` is not an HTTP extension"));
            };
            if entry.state != GuestState::Failed {
                return Err(format!("the extension `{id}` has not failed"));
            }
            entry.window.clear();
            entry.restarts_made = 0;
            entry.epoch += 1;
            entry.error = None;
            entry.epoch
        };
        self.start_extension(id, epoch).await;
        Ok(())
    }

    /// Stops every supervised HTTP extension cleanly.
    pub(crate) async fn shutdown_all(&self) {
        let running: Vec<(String, RunningProcess)> = {
            let mut entries = self.entries.lock();
            let mut list = Vec::new();
            for (id, entry) in entries.iter_mut() {
                entry.epoch += 1;
                entry.state = GuestState::Stopped;
                if let Some(proc) = entry.running.take() {
                    list.push((id.clone(), proc));
                }
            }
            list
        };
        for (id, proc) in running {
            self.stop_process(&id, proc).await;
        }
        self.changed();
    }

    async fn start_extension(self: &Arc<Self>, id: &str, epoch: u64) {
        let Some(bridge) = self.bridge.lock().clone() else {
            return;
        };
        let (package, runtime, logs) = {
            let mut entries = self.entries.lock();
            let Some(entry) = entries.get_mut(id) else {
                return;
            };
            if entry.epoch != epoch {
                return;
            }
            let Some(PackageRuntime::Http(runtime)) = entry.package.runtime.clone() else {
                return;
            };
            entry.state = GuestState::Starting;
            entry.error = None;
            (entry.package.clone(), runtime, entry.logs.clone())
        };
        self.changed();

        let token = bridge.issue_token(id, package.data_root.clone(), package.settings.clone());
        let host_url = bridge.url();
        let context = self.context.clone();
        let pkg_for_launch = package.clone();
        let rt_for_launch = runtime.clone();
        let token_for_launch = token.clone();

        let prepared = tokio::task::spawn_blocking(move || {
            prepare_http_launch(
                &context.executor,
                context.sandbox.as_ref(),
                &context.workspace,
                &pkg_for_launch,
                &rt_for_launch,
                &host_url,
                &token_for_launch,
            )
        })
        .await;

        let launch = match prepared {
            Ok(Ok(launch)) => launch,
            Ok(Err(error)) => {
                self.mark_start_failed(id, epoch, error);
                return;
            }
            Err(error) => {
                self.mark_start_failed(id, epoch, format!("launch preparation failed: {error}"));
                return;
            }
        };

        let client = match ExtensionClient::new(launch.port, token) {
            Ok(client) => client,
            Err(error) => {
                self.mark_start_failed(id, epoch, error);
                return;
            }
        };

        let started = spawn_http_process(&self.context.executor, id, launch, logs.clone());
        let (receipt, process_id) = match started {
            Ok(started) => started,
            Err(error) => {
                self.mark_start_failed(id, epoch, error);
                return;
            }
        };

        if let Err(error) = wait_for_health(&self.context.executor, &receipt, &client).await {
            let _ = terminate_reserved_executor(&self.context.executor, &receipt);
            let _ = wait_reserved_executor(&self.context.executor, &receipt, SHUTDOWN_WAIT);
            let _ = dispose_reserved_executor(&self.context.executor, &receipt);
            bridge.revoke_owner(id);
            self.mark_start_failed(id, epoch, error);
            return;
        }

        let watcher = self.spawn_exit_watcher(id.to_string(), epoch, receipt.clone());
        let mut stale = None;
        {
            let mut entries = self.entries.lock();
            if let Some(entry) = entries.get_mut(id) {
                if entry.epoch == epoch {
                    entry.state = GuestState::Running;
                    entry.error = None;
                    entry.running = Some(RunningProcess {
                        receipt,
                        process_id,
                        client,
                        watcher,
                    });
                    log::info!("extension {id}: running on port (pid {process_id})");
                } else {
                    stale = Some(RunningProcess {
                        receipt,
                        process_id,
                        client,
                        watcher,
                    });
                }
            } else {
                stale = Some(RunningProcess {
                    receipt,
                    process_id,
                    client,
                    watcher,
                });
            }
        }
        if let Some(proc) = stale {
            self.stop_process(id, proc).await;
        }
        self.changed();
    }

    fn mark_start_failed(&self, id: &str, epoch: u64, error: String) {
        log::warn!("extension {id}: failed to start: {error}");
        let mut entries = self.entries.lock();
        if let Some(entry) = entries.get_mut(id) {
            if entry.epoch == epoch {
                entry.state = GuestState::Failed;
                entry.error = Some(error);
            }
        }
        drop(entries);
        self.changed();
    }

    fn spawn_exit_watcher(
        self: &Arc<Self>,
        id: String,
        epoch: u64,
        receipt: ReservedExecutorReceipt,
    ) -> JoinHandle<()> {
        let supervisor = Arc::clone(self);
        tokio::spawn(async move {
            let executor = supervisor.context.executor.clone();
            let receipt_wait = receipt.clone();
            let status = tokio::task::spawn_blocking(move || loop {
                match wait_reserved_executor(&executor, &receipt_wait, Duration::from_millis(250)) {
                    Ok(Some(status)) => return Ok(status),
                    Ok(None) => continue,
                    Err(error) => return Err(error),
                }
            })
            .await;

            let exit_status = match status {
                Ok(Ok(status)) => Some(status.to_string()),
                _ => None,
            };
            let _ = dispose_reserved_executor(&supervisor.context.executor, &receipt);

            let maybe_delay = {
                let mut entries = supervisor.entries.lock();
                let Some(entry) = entries.get_mut(&id) else {
                    return;
                };
                if entry.epoch != epoch {
                    return;
                }
                entry.running = None;
                entry.last_exit = Some(GuestExitReport {
                    cause: GuestExitCause::Exited,
                    reason: None,
                    status: exit_status.clone(),
                });
                let (_, delay) = entry.window.next(&supervisor.policy, Instant::now());
                match delay {
                    Some(delay) => {
                        entry.state = GuestState::Restarting;
                        entry.restarts_made += 1;
                        entry.error = Some(format!(
                            "process exited unexpectedly ({}); restarting in {}s",
                            exit_status.as_deref().unwrap_or("unknown"),
                            delay.as_secs()
                        ));
                        Some(delay)
                    }
                    None => {
                        entry.state = GuestState::Failed;
                        entry.error = Some(format!(
                            "process exited repeatedly ({}); stopped until retried",
                            exit_status.as_deref().unwrap_or("unknown")
                        ));
                        None
                    }
                }
            };

            if let Some(bridge) = supervisor.bridge.lock().clone() {
                bridge.revoke_owner(&id);
            }
            if let Some(cb) = supervisor.on_stop.lock().clone() {
                cb(&id);
            }
            supervisor.changed();

            if let Some(delay) = maybe_delay {
                tokio::time::sleep(delay).await;
                let next_epoch = {
                    let mut entries = supervisor.entries.lock();
                    let Some(entry) = entries.get_mut(&id) else {
                        return;
                    };
                    if entry.epoch != epoch || entry.state != GuestState::Restarting {
                        return;
                    }
                    entry.window.record(Instant::now());
                    entry.epoch += 1;
                    entry.epoch
                };
                supervisor.start_extension(&id, next_epoch).await;
            }
        })
    }

    async fn stop_process(&self, id: &str, proc: RunningProcess) {
        proc.watcher.abort();
        if let Some(bridge) = self.bridge.lock().clone() {
            bridge.revoke_owner(id);
        }
        if let Some(cb) = self.on_stop.lock().clone() {
            cb(id);
        }
        proc.client.shutdown().await;
        let executor = self.context.executor.clone();
        let receipt = proc.receipt;
        let _ = tokio::task::spawn_blocking(move || {
            let ended = wait_reserved_executor(&executor, &receipt, SHUTDOWN_WAIT)
                .ok()
                .flatten()
                .is_some();
            if !ended {
                let _ = terminate_reserved_executor(&executor, &receipt);
                let _ = wait_reserved_executor(&executor, &receipt, SHUTDOWN_WAIT);
            }
            let _ = dispose_reserved_executor(&executor, &receipt);
        })
        .await;
    }

    fn changed(&self) {
        self.changes.send_modify(|rev| *rev = rev.saturating_add(1));
    }
}

fn launch_identity(package: &GuestPackage, revision: u64) -> String {
    let mut text = format!(
        "{:?}",
        (
            &package.version,
            &package.runtime,
            &package.root,
            &package.data_root,
            &package.name,
        )
    );
    if package.linked {
        text.push_str(&format!(" linked {revision}"));
    }
    text
}

fn spawn_http_process(
    executor: &hanafubuki_agent_process::executor::ExecutorManager,
    id: &str,
    launch: super::launch::PreparedHttpLaunch,
    logs: Arc<LogBuffer>,
) -> Result<(ReservedExecutorReceipt, u32), String> {
    let executor_id = format!(
        "ext-http-{id}-{}",
        NEXT_HTTP_PROC.fetch_add(1, Ordering::Relaxed)
    );
    let owner = ProcessOwnerId::generate();
    let reservation = reserve_executor_id(executor, &executor_id, &owner)?;
    let request = ExecutorStartRequest {
        executor_id: Some(executor_id),
        command: launch.argv,
        cwd: Some(launch.cwd),
        environment_inheritance: launch.env_inheritance,
        env: launch.env,
        io_mode: ExecutorIoMode::Pipe,
        stream_stdin: false,
        stream_output: true,
        cols: None,
        rows: None,
        timeout_ms: None,
        output_bytes_cap: None,
    };
    let (_, receipt, pipes) = match start_reserved_pipe_executor(executor, request, &reservation) {
        Ok(started) => started,
        Err(error) => {
            release_executor_reservation(executor, &reservation);
            return Err(error);
        }
    };
    let pid = pipes.process_id;
    let out_logs = logs.clone();
    let _ = spawn_contained_thread(FaultOwner::Core, "ext-http-stdout", move || {
        let reader = BufReader::new(pipes.stdout);
        for line in reader.lines().map_while(Result::ok) {
            out_logs.push_line("stdout", &line);
        }
    });
    let err_logs = logs;
    let _ = spawn_contained_thread(FaultOwner::Core, "ext-http-stderr", move || {
        let reader = BufReader::new(pipes.stderr);
        for line in reader.lines().map_while(Result::ok) {
            err_logs.push_line("stderr", &line);
        }
    });
    Ok((receipt, pid))
}

async fn wait_for_health(
    executor: &hanafubuki_agent_process::executor::ExecutorManager,
    receipt: &ReservedExecutorReceipt,
    client: &ExtensionClient,
) -> Result<(), String> {
    let deadline = Instant::now() + STARTUP_HEALTH_TIMEOUT;
    loop {
        if client.health(Duration::from_millis(500)).await.is_ok() {
            return Ok(());
        }
        let exec = executor.clone();
        let rcpt = receipt.clone();
        let exited = tokio::task::spawn_blocking(move || {
            wait_reserved_executor(&exec, &rcpt, Duration::ZERO)
                .ok()
                .flatten()
        })
        .await
        .ok()
        .flatten();
        if let Some(status) = exited {
            return Err(format!(
                "extension process exited before becoming healthy ({status})"
            ));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "extension did not answer GET /health within {}s",
                STARTUP_HEALTH_TIMEOUT.as_secs()
            ));
        }
        tokio::time::sleep(HEALTH_POLL_INTERVAL).await;
    }
}

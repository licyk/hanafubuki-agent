use serde::{Deserialize, Serialize};

/// Where a guest is in its lifecycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GuestState {
    /// Not running: its package is off, or the guest host is.
    Stopped,
    /// Not started: its runtime does not run here, or its permissions are
    /// not granted.
    Blocked,
    Starting,
    Running,
    /// It failed while running, and restarts after the restart policy's
    /// delay.
    Restarting,
    /// It stays failed until it is retried: its start failed, or it failed
    /// more often than the restart policy allows.
    Failed,
}

/// A guest's status: its state, why it is not running, and how its last
/// process ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestStatus {
    pub state: GuestState,
    /// Why it is blocked or failed. It can quote the guest's own words.
    pub error: Option<String>,
    /// How its last process ended, once one has.
    pub last_exit: Option<GuestExitReport>,
    /// The end of what its process wrote to stderr (at most 16 KiB): the
    /// running process's, else the last one's.
    pub stderr_tail: String,
    /// Its automatic restarts within the restart policy's window.
    pub restarts: usize,
    /// The running process's id.
    pub process_id: Option<u32>,
    /// What of its declared contributions was left out when it last
    /// started, and what the Agent's calls into it went without (a context
    /// section it did not give in time, say).
    pub issues: Vec<String>,
}

/// How a guest's process ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestExitReport {
    pub cause: GuestExitCause,
    /// Why the Agent killed it: a call past its deadline, a broken
    /// protocol. It can quote the guest's own words.
    pub reason: Option<String>,
    /// The exit status as the platform reports it (`exit status: 1`,
    /// `signal: 9 (SIGKILL)`); none when it could not be observed.
    pub status: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GuestExitCause {
    /// It exited on its own.
    Exited,
    /// The Agent killed it.
    Killed,
    /// Its fiber stopped it.
    Disposed,
}

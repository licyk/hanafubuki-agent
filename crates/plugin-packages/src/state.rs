//! A guest's state as the guest host tracks it, and as its status reports
//! it.

use std::sync::Arc;

use hanafubuki_agent_contracts::ContextSectionKind;
use hanafubuki_agent_host::{RestartPolicy, RestartWindow};
use kardia_core::FiberId;
use kardia_hmr::{ExitCause, GuestExit, GuestHandle};

pub use hanafubuki_agent_packages::{GuestExitCause, GuestExitReport, GuestState, GuestStatus};

fn exit_report(exit: &GuestExit) -> GuestExitReport {
    let (cause, reason) = match &exit.cause {
        ExitCause::Exited => (GuestExitCause::Exited, None),
        ExitCause::Killed(reason) => (GuestExitCause::Killed, Some(reason.clone())),
        ExitCause::Disposed => (GuestExitCause::Disposed, None),
        _ => (GuestExitCause::Exited, None),
    };
    GuestExitReport {
        cause,
        reason,
        status: exit.status.map(|status| status.to_string()),
    }
}

/// What the guest host keeps of one guest.
pub(crate) struct GuestRecord {
    pub(crate) state: GuestState,
    pub(crate) error: Option<String>,
    /// The process of its current (or last) start.
    pub(crate) handle: Option<GuestHandle>,
    pub(crate) last_exit: Option<Arc<GuestExit>>,
    /// Whether its current start became active: a failure after that is a
    /// fault the restart loop answers, one before it a failed start.
    pub(crate) started: bool,
    /// A reload can replace the fiber without replacing the package record.
    /// Kardia's restart policy belongs to one fiber for its whole lifetime.
    pub(crate) recovery_fiber: Option<FiberId>,
    /// The automatic restarts kardia made, as its fiber reports them.
    pub(crate) restarts_made: usize,
    pub(crate) window: RestartWindow,
    /// What its last start left out of its contributions.
    pub(crate) issues: Vec<String>,
    /// The kind of its prompt fragments while it runs and has a prompt.
    pub(crate) prompt: Option<ContextSectionKind>,
    /// Changed by every decision about the guest (a new package, a retry, a
    /// scheduled restart), so a restart scheduled before it does not run.
    pub(crate) epoch: u64,
    /// The revision of its linked directory its entry is named after.
    pub(crate) revision: u64,
}

impl GuestRecord {
    pub(crate) fn new(state: GuestState) -> Self {
        Self {
            state,
            error: None,
            handle: None,
            last_exit: None,
            started: false,
            window: RestartWindow::default(),
            recovery_fiber: None,
            restarts_made: 0,
            issues: Vec::new(),
            prompt: None,
            epoch: 0,
            revision: 0,
        }
    }

    pub(crate) fn status(&self, policy: &RestartPolicy) -> GuestStatus {
        let running = matches!(self.state, GuestState::Starting | GuestState::Running);
        let live = self
            .handle
            .as_ref()
            .filter(|handle| running && handle.exit().is_none());
        let tail = match (live, &self.last_exit) {
            (Some(handle), _) => handle.stderr_tail(),
            (None, Some(exit)) => exit.stderr_tail.clone(),
            (None, None) => Vec::new(),
        };
        GuestStatus {
            state: self.state,
            error: self.error.clone(),
            last_exit: self.last_exit.as_deref().map(exit_report),
            stderr_tail: String::from_utf8_lossy(&tail).into_owned(),
            restarts: {
                let _ = policy;
                self.restarts_made
            },
            process_id: live.and_then(GuestHandle::id),
            issues: self.issues.clone(),
        }
    }
}

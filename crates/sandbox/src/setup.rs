//! Explicit setup entry point for standalone and embedded frontends.

/// Installs the elevated Windows sandbox after Windows asks for administrator
/// consent. Blocks until setup ends; call it off the frontend's event loop.
/// Configuration is changed by the caller only after this succeeds.
#[cfg(windows)]
pub fn setup_windows_sandbox() -> Result<(), String> {
    crate::windows::elevated::setup()
}

#[cfg(not(windows))]
pub fn setup_windows_sandbox() -> Result<(), String> {
    Err("Windows sandbox setup is only available on Windows".into())
}

/// Paths with old account reads, ambiguous grants, or inspection errors.
#[derive(Debug, Default)]
pub struct WindowsGrantReport {
    pub matched: Vec<String>,
    pub review: Vec<String>,
    pub errors: Vec<String>,
}

/// Inspect the current installation's old profile grants. Only explicit repair
/// removes matching grants. Rerunning after a partial repair is safe.
pub fn windows_profile_grants(repair: bool) -> Result<WindowsGrantReport, String> {
    #[cfg(windows)]
    {
        crate::windows::elevated::profile_grants(repair)
    }
    #[cfg(not(windows))]
    {
        let _ = repair;
        Err("Windows sandbox grants are only available on Windows".into())
    }
}

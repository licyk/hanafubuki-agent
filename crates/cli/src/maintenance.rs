//! Maintenance uses the configuration and installation of the serving process.
use hanafubuki_agent_app_server::ServerMaintenance;
use hanafubuki_agent_app_server_protocol::maintenance::MaintenanceAction;
use hanafubuki_agent_update::Installation;

pub(crate) fn handler(standalone: &crate::agent::Standalone, safe_mode: bool) -> ServerMaintenance {
    let config = standalone.runtime.config().clone();
    let paths = standalone.runtime.storage_paths().clone();
    let cwd = standalone.cwd.clone();
    // A replaced process can no longer resolve its own executable on Linux.
    let installation = Installation::current().map_err(|e| e.to_string());
    std::sync::Arc::new(move |action| {
        if action == MaintenanceAction::Doctor {
            return Ok(crate::doctor::serving(&config, &paths, &cwd, safe_mode));
        }
        let installation = installation.as_ref().map_err(Clone::clone)?;
        let client =
            crate::update::client(&crate::update::proxy(&config)).map_err(|e| e.message)?;
        match action {
            MaintenanceAction::CheckUpdates => {
                let installed = installation
                    .installed_version()
                    .map_err(|e| e.to_string())?;
                crate::update::report(installation, &client, Some(&paths.root), installed)
            }
            MaintenanceAction::Update => {
                crate::update::install_report(installation, &client, false, Some(&paths.root))
            }
            MaintenanceAction::Doctor => unreachable!(),
        }
        .map_err(|e| e.message)
    })
}

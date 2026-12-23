//! `remote`: drives another Agent through this one's `remote` row.
//!
//! The row is the client of the app-server protocol (`/docs/app-server`), so
//! this command is the smallest thing that exercises it end to end: connect
//! to the endpoint `[pluginOptions.remote]` names, create a session unless one
//! is given, put one prompt to it, and write the events it reports until the
//! turn ends.

use std::io::Read;
use std::time::Duration;

use hanafubuki_agent::RemoteEvent;

use crate::agent::{block_on, with_agent};
use crate::cli::{GlobalArgs, RemoteArgs};
use crate::exit::{Failure, FAILURE, SUCCESS};

pub(crate) fn run(global: &GlobalArgs, args: RemoteArgs) -> Result<u8, Failure> {
    let text = prompt_text(args.prompt)?;
    let role = args.role.clone();
    let session = args.session;
    let server = args.server.clone();
    let io = crate::daemon::client_runtime()?;
    if io
        .block_on(crate::daemon::running_target(global))?
        .is_some()
    {
        let config = crate::agent::invocation_config(global)?;
        if global.safe_mode
            || config
                .settings()
                .map_err(Failure::new)?
                .disabled_plugins
                .contains("remote")
        {
            return Err(Failure::new("the remote plugin is disabled"));
        }
        let config = connection_profile(&config)?;
        let config = match &server {
            Some(name) => config
                .endpoint_named(name)
                .ok_or_else(|| Failure::new(format!("no server is configured as `{name}`")))?,
            None => config,
        };
        let service = hanafubuki_agent::RemoteAgentService::rejecting(config, Default::default());
        return io
            .block_on(async {
                service.connect().await?;
                let result = drive(&service, text, role, session).await;
                service.stop();
                result
            })
            .map_err(Failure::new);
    }
    with_agent(global, |agent| {
        block_on(agent, |agent| async move {
            if let Some(name) = server {
                return Err(format!(
                    "no daemon is running; start it before driving server `{name}`"
                ));
            }
            let remote = agent
                .remote_agent()
                .await
                .map_err(|error| error.to_string())?;
            wait_for_connection(&remote).await?;
            drive(&remote, text, role, session).await
        })
    })
}
async fn drive(
    remote: &hanafubuki_agent::RemoteAgentService,
    text: String,
    role: Option<String>,
    session: Option<u64>,
) -> Result<u8, String> {
    let mut events = remote.subscribe()?;
    let session_id = match session {
        Some(session) => {
            remote.resume(session).await?;
            session
        }
        None => remote.create_session(None, role.as_deref()).await?,
    };
    eprintln!("driving session {session_id} on {}", remote.url());
    // This command has no terminal of its own to ask: the row is
    // composed with `RejectAll` and `DismissAll`, so the handshake
    // tells the peer it answers neither. Saying so here is what stops
    // a person reading a failed tool as a fault of the peer's.
    eprintln!(
        "approvals and questions go to nobody: this command composes no decider, so the \
                 peer refuses an approval and cancels a turn whose question it cannot ask \
                 (standard output stays the event stream)"
    );
    let receipt = remote.prompt(session_id, &text).await?;
    eprintln!(
        "turn {} (generation {}) queued",
        receipt.turn_id, receipt.generation
    );
    loop {
        let event = events
            .recv()
            .await
            .map_err(|error| format!("the events stream ended: {error}"))?;
        if let RemoteEvent::ConnectionLost { reason } = &event {
            return Err(format!("lost connection to session {session_id}: {reason}"));
        }
        if matches!(&event, RemoteEvent::ServerShutdown { .. }) {
            return Err(format!("the server shut down during session {session_id}"));
        }
        let RemoteEvent::SessionEvent {
            session_id: from,
            event,
        } = event
        else {
            continue;
        };
        if from != session_id.to_string() {
            continue;
        }
        // The event `exec --json` writes, on standard output, so a
        // caller reads this command the way it reads that one.
        let line = serde_json::to_string(&event)
            .map_err(|error| format!("an event could not be written: {error}"))?;
        println!("{line}");
        match event["kind"]["type"].as_str().unwrap_or_default() {
            "turn_completed" => return Ok(SUCCESS),
            "turn_failed" | "turn_cancelled" => return Ok::<u8, String>(FAILURE),
            _ => {}
        }
    }
}

/// How long the row's worker is given to reach the peer.
const CONNECT_DEADLINE: Duration = Duration::from_secs(60);

/// Waits until the row's connection stands, so a call is not made against a
/// service whose socket the worker has not opened yet.
async fn wait_for_connection(remote: &hanafubuki_agent::RemoteAgentService) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + CONNECT_DEADLINE;
    while remote.connected().is_none() {
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "the peer at {} was not reached within {}s",
                remote.url(),
                CONNECT_DEADLINE.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// The prompt this command sends: the argument, `-`, or standard input.
fn prompt_text(prompt: Option<String>) -> Result<String, Failure> {
    match prompt.as_deref() {
        Some("-") | None => {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|error| Failure::new(format!("standard input: {error}")))?;
            Ok(text)
        }
        Some(text) => Ok(text.to_string()),
    }
}

pub(crate) fn connection_profile(
    config: &hanafubuki_agent::AgentConfig,
) -> Result<hanafubuki_agent::RemoteConfig, Failure> {
    let settings = config.settings().map_err(Failure::new)?;
    let mut options = serde_json::Map::new();
    for &key in hanafubuki_agent::REMOTE_CONFIG_KEYS {
        if let Some(value) = settings.plugin_options.value("remote", key) {
            options.insert(key.to_owned(), value.clone());
        }
    }
    if let Some(servers) = settings
        .plugin_options
        .value("remote", hanafubuki_agent::SERVERS_KEY)
    {
        options.insert(hanafubuki_agent::SERVERS_KEY.to_owned(), servers.clone());
    }
    serde_json::from_value(options.into()).map_err(|e| Failure::new(e.to_string()))
}

#[cfg(test)]
mod tests;

use super::*;
use crate::agent_bridge::PluginsReply;
use crate::plugins::trajectory::{Event, View, OWNER};

impl App {
    pub(super) fn trajectory_event<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        event: Event,
    ) {
        match event {
            Event::Open(choice) => {
                if !choice.is_current() {
                    return;
                }
                match self.bridge.trajectory_client() {
                    Err(message) => self.chat_widget.add_info_message(message),
                    Ok(client) => {
                        let mut view = Box::new(View::new(client, choice));
                        view.divider.width = self.workspace.trajectory_width;
                        self.open_overlay(tui, Overlay::Trajectory(view));
                    }
                }
            }
            Event::Availability(enabled) => {
                crate::commands::directory::trajectory_available(enabled);
                if let Some(view) = self.trajectory_mut() {
                    view.receive(Event::Availability(enabled));
                }
                self.refresh_extension_views();
            }
            event => {
                if let Some(view) = self.trajectory_mut() {
                    let lost = matches!(event, Event::ControlLost(id) if view.client.session == id);
                    view.receive(event);
                    if lost {
                        self.chat_widget.add_info_message("Another client took control of this session. Resume it to inspect the trajectory again.".into());
                    }
                    self.schedule_frame(Instant::now());
                }
            }
        }
    }

    fn trajectory_mut(&mut self) -> Option<&mut View> {
        match &mut self.overlay {
            Some(Overlay::Trajectory(view)) => Some(view),
            _ => self.paused_trajectory.as_deref_mut(),
        }
    }

    pub(super) fn observe_trajectory(&mut self, event: &AppEvent) {
        let Some(view) = self.trajectory_mut() else {
            return;
        };
        match event {
            AppEvent::Agent(event) => view.observe(event),
            AppEvent::AgentStatusChanged => view.invalidate(),
            AppEvent::ExtensionsChanged => view.reload(),
            AppEvent::AgentReply(crate::agent_bridge::AgentReply::ReloadSession(id))
                if *id == view.client.session =>
            {
                view.reload()
            }
            _ => return,
        }
        self.schedule_frame(Instant::now());
    }

    pub(super) fn trajectory_status(&mut self, update: &TurnUpdate) {
        if let TurnUpdate::Plugins(
            PluginsReply::Loaded { state, .. }
            | PluginsReply::Failed {
                state: Some(state), ..
            },
        ) = update
        {
            let available =
                !state.safe_mode && state.builtins.iter().any(|p| p.name == OWNER && p.enabled);
            let available = self.bridge.supports_trajectory() && available;
            crate::commands::directory::trajectory_available(available);
            // The plugin page turned the trajectory plugin off (or safe mode
            // is on): unlike a dropped connection, that is the server saying
            // the feature is gone, so an open view closes.
            if let Some(view) = self.trajectory_mut() {
                view.receive(Event::Availability(available));
            }
        }
        if let TurnUpdate::SessionOpened(_) = update {
            if let Some(view) = self.trajectory_mut() {
                view.reload();
            }
        }
    }

    /// A prompt must stay answerable while watching a turn. Keep the view
    /// and its selection off screen until the blocking request is resolved.
    pub(super) fn sync_trajectory<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) {
        let active = matches!(self.overlay, Some(Overlay::Trajectory(_)));
        let view = match &self.overlay {
            Some(Overlay::Trajectory(view)) => view,
            _ => match self.paused_trajectory.as_ref() {
                Some(view) => view,
                None => return,
            },
        };
        self.workspace.trajectory_width = view.divider.width;
        let current = self.bridge.session_id() == Some(view.client.session)
            && self.bridge.drives(&view.client.backend);
        // An open view outlives a transient loss of availability: a dropped
        // connection (`ExtensionsOffline`) hides the command from the
        // directory — the view stays, and its reads retry once the peer is
        // back. Closing is for the user's Esc, a session this interface no
        // longer drives, and the server saying the feature is gone
        // (`Event::Availability(false)` / a page the server no longer has).
        if view.is_done() || !current {
            let unavailable = current && view.unavailable();
            self.paused_trajectory = None;
            if active {
                self.overlay = None;
                self.leave_alt_screen(tui);
            }
            if unavailable {
                self.chat_widget.add_info_message(
                    "Trajectory is unavailable. Check the server plugin in /config plugins.".into(),
                );
            }
            return;
        }
        if self.chat_widget.has_blocking_request() {
            if active {
                if let Some(Overlay::Trajectory(mut view)) = self.overlay.take() {
                    view.suspend();
                    self.paused_trajectory = Some(view);
                }
                self.leave_alt_screen(tui);
            }
        } else if self.overlay.is_none() {
            if let Some(view) = self.paused_trajectory.take() {
                self.open_overlay(tui, Overlay::Trajectory(view));
            }
        }
    }
}

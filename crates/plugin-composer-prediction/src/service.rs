use hanafubuki_agent_contracts::CancellationToken;
pub use hanafubuki_agent_session_types::{AgentComposerPrediction, AgentComposerPredictionRequest};
use hanafubuki_agent_session_types::{AgentError, AgentSessionId};
use kardia_core::{Context, Disposer, PluginDef};
use parking_lot::Mutex;
use std::{collections::VecDeque, future::Future, pin::Pin, sync::Arc, time::Duration};

pub const COMPOSER_PREDICTION_PLUGIN: &str = "composer-prediction";
pub const DEFAULT_PREDICTION_TIMEOUT_MS: u64 = 15_000;

pub trait ComposerPredictionPort: Send + Sync {
    fn sample(
        &self,
        request: AgentComposerPredictionRequest,
        prompt: String,
        cancellation: CancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<Option<String>, AgentError>> + Send + '_>>;
}

pub fn composer_prediction_plugin(port: Arc<dyn ComposerPredictionPort>) -> PluginDef {
    PluginDef::new(move |ctx: Context, options: serde_json::Value| {
        let port = port.clone();
        async move {
            let enabled = options
                .get("predictions")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            let alternatives = options
                .get("predictionAlternatives")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let timeout_ms = options
                .get("predictionTimeoutMs")
                .and_then(serde_json::Value::as_u64)
                .filter(|v| (1000..=60_000).contains(v))
                .unwrap_or(DEFAULT_PREDICTION_TIMEOUT_MS);
            let stopping = CancellationToken::default();
            let cancellation = stopping.clone();
            ctx.defer(
                "composer prediction",
                Disposer::new(move || cancellation.cancel()),
            )?;
            ctx.provide_arc_as(
                COMPOSER_PREDICTION_PLUGIN,
                Arc::new(ComposerPredictionService {
                    port,
                    enabled,
                    alternatives,
                    timeout: Duration::from_millis(timeout_ms),
                    stopping,
                    state: Mutex::new(State::default()),
                }),
            )?;
            Ok(())
        }
    })
    .name(COMPOSER_PREDICTION_PLUGIN)
    .provides([COMPOSER_PREDICTION_PLUGIN])
}

pub struct ComposerPredictionService {
    port: Arc<dyn ComposerPredictionPort>,
    enabled: bool,
    alternatives: bool,
    timeout: Duration,
    stopping: CancellationToken,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    active: Option<(AgentComposerPredictionRequest, CancellationToken)>,
    // A cancel message may cross its request in a host's IPC. Keep a bounded
    // set of recent editing epochs so that a late arrival cannot sample.
    cancelled: VecDeque<(AgentSessionId, u64)>,
}

impl ComposerPredictionService {
    pub async fn predict(
        &self,
        request: AgentComposerPredictionRequest,
    ) -> Result<Option<AgentComposerPrediction>, AgentError> {
        if !self.enabled || self.stopping.is_cancelled() {
            return Ok(None);
        }
        let token = self.stopping.child();
        {
            let mut state = self.state.lock();
            if state
                .cancelled
                .contains(&(request.session_id, request.composer_epoch))
            {
                return Ok(None);
            }
            let active = &mut state.active;
            if active
                .as_ref()
                .is_some_and(|(current, _)| *current == request)
            {
                return Ok(None);
            }
            if let Some((_, previous)) = active.take() {
                previous.cancel();
            }
            *active = Some((request, token.clone()));
        }
        let call = self.port.sample(
            request,
            super::prediction::prompt(self.alternatives),
            token.clone(),
        );
        tokio::pin!(call);
        let result = tokio::select! {
            reply = &mut call => reply,
            () = tokio::time::sleep(self.timeout) => { token.cancel(); call.await }
        };
        let current = {
            let mut state = self.state.lock();
            let active = &mut state.active;
            if active
                .as_ref()
                .is_some_and(|(current, _)| *current == request)
            {
                active.take();
                true
            } else {
                false
            }
        };
        if !current || token.is_cancelled() {
            return Ok(None);
        }
        let candidates = result?
            .map(|reply| super::prediction::parse(&reply, self.alternatives))
            .unwrap_or_default();
        Ok((!candidates.is_empty()).then_some(AgentComposerPrediction {
            request,
            candidates,
        }))
    }

    pub fn cancel(&self, session_id: AgentSessionId, composer_epoch: u64) {
        let mut state = self.state.lock();
        let cancelled = (session_id, composer_epoch);
        if !state.cancelled.contains(&cancelled) {
            if state.cancelled.len() >= 64 {
                state.cancelled.pop_front();
            }
            state.cancelled.push_back(cancelled);
        }
        let active = &mut state.active;
        if active.as_ref().is_some_and(|(current, _)| {
            current.session_id == session_id && current.composer_epoch == composer_epoch
        }) {
            if let Some((_, token)) = active.take() {
                token.cancel();
            }
        }
    }
}

#[cfg(test)]
mod tests;

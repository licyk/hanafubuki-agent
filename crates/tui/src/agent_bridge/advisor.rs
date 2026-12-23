// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The `/advisor` menu's calls onto the facade: the session's advisor
//! status, one consultation, activating or deactivating the Advisor, and
//! its retained outcome statistics.

use super::sessions::{reply, SessionCall, SessionReply};
use super::{AgentBridge, TurnUpdate};

impl AgentBridge {
    fn consult_advisor(&self, question: String) -> Result<Option<TurnUpdate>, String> {
        let id = self.current_id()?;
        let backend = self.backend.clone();
        self.spawn_session_call("advisor", async move {
            let answer = backend
                .consult_advisor(id, question)
                .await
                .map_err(|e| e.to_string())?;
            let usage = answer
                .usage
                .as_ref()
                .map(|u| format!(" · {} in / {} out", u.input_tokens, u.output_tokens))
                .unwrap_or_default();
            let scout = answer
                .scout_usage
                .as_ref()
                .map(|u| format!(" · Scout {} in / {} out", u.input_tokens, u.output_tokens))
                .unwrap_or_default();
            Ok(SessionReply::AdvisorMessage(format!(
                "Advisor ({}/{}){usage}{scout}\n{}",
                answer.provider, answer.model, answer.text
            )))
        });
        Ok(None)
    }

    fn activate_advisor(&self, active: bool) -> Result<Option<TurnUpdate>, String> {
        let id = self.current_id()?;
        let backend = self.backend.clone();
        self.spawn_session_call("advisor", async move {
            backend
                .set_advisor_active(id, active)
                .await
                .map_err(|e| e.to_string())?;
            Ok(SessionReply::AdvisorMessage(
                if active {
                    "Advisor activated."
                } else {
                    "Advisor deactivated."
                }
                .into(),
            ))
        });
        Ok(None)
    }

    /// The advisor's calls: the menu's status, its statistics, one
    /// consultation, and activating or deactivating it.
    pub(super) fn advisor_call(&mut self, call: SessionCall) -> Result<Option<TurnUpdate>, String> {
        match call {
            SessionCall::AdvisorMenu => {
                let Some(id) = self.session_id else {
                    return Ok(Some(reply(SessionReply::AdvisorMenu(None))));
                };
                let backend = self.backend.clone();
                self.spawn_session_call("advisor", async move {
                    let status = backend.advisor_status(id).await?;
                    Ok(SessionReply::AdvisorMenu(status))
                });
                Ok(None)
            }
            SessionCall::AdvisorStats => {
                let backend = self.backend.clone();
                self.spawn_session_call("advisor", async move {
                    let s = backend.advisor_stats().await?;
                    Ok(SessionReply::AdvisorStats(s))
                });
                Ok(None)
            }
            SessionCall::AdvisorManual(question) => self.consult_advisor(question),
            SessionCall::AdvisorActive(active) => self.activate_advisor(active),
            _ => Ok(None),
        }
    }
}

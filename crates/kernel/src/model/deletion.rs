use super::ConfirmedAgentSessionDeletion;
/// A deletion prepared for a session and the descendants deleted with it,
/// each held at the generation and revision it had when prepared. The
/// session itself is first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedAgentSessionDeletion {
    pub(crate) sessions: Vec<ConfirmedAgentSessionDeletion>,
}

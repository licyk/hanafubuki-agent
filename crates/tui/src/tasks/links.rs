use super::{AgentSessionId, AgentTerminalTarget, Section, Tasks};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Related {
    Agent(AgentSessionId),
    Terminal(AgentTerminalTarget),
}

impl Tasks {
    pub(super) fn links(&self) -> Vec<(Related, String)> {
        let Some(view) = &self.view else {
            return vec![];
        };
        let rows = &view.tasks;
        match self.section {
            Section::Agents => {
                let Some(agent) = rows.agents.get(self.selected()) else {
                    return vec![];
                };
                rows.agents
                    .iter()
                    .filter(|child| child.parent_session_id == agent.session_id)
                    .map(|child| (Related::Agent(child.session_id), child.title.clone()))
                    .chain(
                        rows.terminals
                            .iter()
                            .filter(|row| row.owner == agent.session_id)
                            .map(|row| {
                                (
                                    Related::Terminal(row.target()),
                                    format!(
                                        "#{}  {}",
                                        row.terminal.execution_id.value(),
                                        row.terminal.command.lines().next().unwrap_or_default()
                                    ),
                                )
                            }),
                    )
                    .collect()
            }
            Section::Terminals => {
                let Some(row) = rows.terminals.get(self.selected()) else {
                    return vec![];
                };
                rows.agents
                    .iter()
                    .find(|agent| agent.session_id == row.owner)
                    .map(|agent| (Related::Agent(agent.session_id), agent.title.clone()))
                    .into_iter()
                    .collect()
            }
        }
    }

    pub(super) fn cycle_link(&mut self, backwards: bool) {
        let links = &self.screen.links;
        if links.is_empty() {
            return;
        }
        let index = self
            .focus
            .and_then(|id| links.iter().position(|(target, _)| *target == id));
        let next = match (index, backwards) {
            (None, false) => 0,
            (None, true) => links.len() - 1,
            (Some(i), true) => (i + links.len() - 1) % links.len(),
            (Some(i), false) => (i + 1) % links.len(),
        };
        self.focus = Some(links[next].0);
    }

    pub(super) fn jump(&mut self, target: Related) {
        let Some(view) = &self.view else { return };
        let (section, index) = match target {
            Related::Agent(id) => (
                Section::Agents,
                view.tasks
                    .agents
                    .iter()
                    .position(|row| row.session_id == id),
            ),
            Related::Terminal(target) => (
                Section::Terminals,
                view.tasks
                    .terminals
                    .iter()
                    .position(|row| row.target() == target),
            ),
        };
        if let Some(index) = index {
            self.select_section(section);
            self.select(index);
            self.in_details = false;
        }
    }
}

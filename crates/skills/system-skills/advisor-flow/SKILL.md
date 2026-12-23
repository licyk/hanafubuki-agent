---
name: advisor-flow
description: Use when the user requests an Advisor second opinion or asks how to configure or activate Advisor.
---

# Advisor consultations

The user selects the Advisor provider and model in the shared settings catalog. In the terminal, `/advisor` opens the Advisor menu: **Configure Advisor…** opens those settings, **Enable Advisor** activates the workflow, **Disable Advisor** deactivates it, and **Ask the Advisor a question…** asks one consultation while the workflow is inactive.

Standalone settings are stored under `[pluginOptions.advisor]` in your `config.toml`. Run `hanafubuki-agent config path` to locate it.

When `ask_advisor` is available, ask the decision you need help with in `question`. Put your proposed approach and the checks you have actually run in the optional `draft`. Both fields go to the configured Advisor provider. Keep any evidence the user withheld out of these fields.

Evaluate the answer against the workspace and the user's requirements. The Executor remains responsible for edits and verification. Identify any assumption in the advice that would change the outcome before acting on it.

Use `followUpTo` with the returned advice ID for a related question. If the evidence has expired, request a fresh review. When optional feedback recording is available, use `record_advisor_outcome` once the user or the work establishes the adoption and validation result.

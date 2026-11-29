# Review kit

Install this directory's `package/` to add a reviewer role, a Skill, a command
imported as a second Skill, a session-start hook and a local stdio MCP server.
The server uses the Python MCP SDK. Install `uv` on the Agent's PATH. Its
first run resolves the dependency declared in `package/rubric.py`; the
following command prepares it before starting the Agent (Unix shell):

```sh
uv run --script package/rubric.py </dev/null
hanafubuki-agent plugins validate package
hanafubuki-agent plugins add package
hanafubuki-agent plugins info review-kit@local
hanafubuki-agent mcp connect review-rubric
```

The connection reports one tool, `checklist`. Start the Agent with
`--role review-kit:reviewer` and ask for the review questions for the
`behavior` topic using the MCP tool. It returns “Which input changed behavior?
What does the caller now observe?”

`skills list` includes `review-checklist` and `source-command-summarize-review`.
In the TUI, open `/hooks` to review and trust the session-start hook; the
next new session receives its reminder on the first turn.

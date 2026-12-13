# Agent Notes

## Project

**hanafubuki-agent** is an AI coding and operations agent that runs in two
modes: standalone, as the `hanafubuki-agent` command-line and terminal (TUI)
application, and embedded, as a Rust library a host application builds on.
Hanafubuki is such a host. Dependencies point one way: this repository depends
on no Hanafubuki crate, from any source, and Hanafubuki depends on it
(`cargo xtask check-dependencies` enforces this).

This file holds the rules every change needs; the documentation site's
Development and Embedding pages hold the rest, each the only copy of its
rules. Read the ones a change touches before changing behavior, and update
them (both languages) when the design changes. They are published at
`https://licyk.github.io/hanafubuki-agent/docs/<slug>/`; the English source
of each is `site/content/docs/<slug>.en.mdx`, its Chinese twin `<slug>.mdx`.

| Page (English source) | Read before changing |
| --- | --- |
| [Plugin rules](site/content/docs/plugin-rules.en.mdx) | Any tool, context section, approval rule, continuation hook or observer; the plugin host, its manifest and the plugin configuration; the crate boundaries ("Crates and dependencies"); the host interface a host embeds the Agent through; testing a plugin and the goldens. |
| [Architecture](site/content/docs/architecture.en.mdx) | The Agent as a whole: crates, plugin host and faults, tool planning and pipeline, context, thinking, storage, MCP, the model API, the terminal interface and the port's changes, and why the less obvious choices were made. |
| [TUI interaction and visual design](site/content/docs/architecture.en.mdx#tui-interaction-and-visual-design) | Any terminal view or UI plugin, including animation, layout, resizing, keyboard and pointer input, focus, styling, hints, help and confirmations. |
| [Internals](site/content/docs/internals.en.mdx) | The Agent as built in detail: staged commits, the execution-progress queue, request images, session wait signals, the history store's refusals and quarantine, MCP repairs and diagnostics, Skill issues, model-api's tolerant decoding, the crash-loop marker. |
| [Embedding the Agent](site/content/docs/embedding.en.mdx), [Host plugins](site/content/docs/host-plugins.en.mdx) | The facade a host embeds (`AgentRuntime`, `AgentHostPorts`), the panic-hook bridge, the data directory's lock, start and shutdown; plugins a host writes. |
| [Command-line reference](site/content/docs/cli-reference.en.mdx), [exec](site/content/docs/exec.en.mdx), [exec --json events](site/content/docs/json-events.en.mdx), [Exit codes](site/content/docs/exit-codes.en.mdx), [Terminal interface](site/content/docs/terminal-interface.en.mdx) | The `hanafubuki-agent` command line: its commands and flags, `exec`'s output formats, approvals and exit codes, the event stream's stability rule, the terminal interface's keys and commands. |
| [Configuration](site/content/docs/configuration.en.mdx), [Configuration layers](site/content/docs/config-layers.en.mdx), [Configuration reference](site/content/docs/config-reference.en.mdx), [Configuration recovery](site/content/docs/recovery.en.mdx) | The standalone configuration: locations, layers, keys, repairs. |
| [Building and testing](site/content/docs/building-testing.en.mdx), [Contributing](site/content/docs/contributing.en.mdx) | The `cargo xtask` checks, the goldens and history corpora, CI; commit style, the twins shared with Hanafubuki, the licence. |
| [Releasing](site/content/docs/releasing.en.mdx) | The release workflow (`release.yml`), the crates' packaging, the binary archives and their third-party license file (`about.toml`, `about.hbs`). |

## Development Principles

- Internal APIs and persisted formats are unstable. Prefer clean breaking
  changes when they improve the design; unless compatibility is requested,
  remove obsolete structures and update current callers, tests, and documents
  rather than preserving aliases, migrations, or deprecated paths. A format may
  change, but its reader never deletes user data: it decodes tolerantly and
  quarantines what it cannot use.
- Implement the smallest coherent design satisfying the requirement and these
  contracts. Do not add speculative flexibility, redundant phases/state,
  hypothetical workflows, extension points, or stricter process.
- Avoid excessive checks and overly strict field validation. Validate only what
  is necessary for correct operation, and tolerate unknown fields in
  configuration files and upstream data instead of rejecting otherwise usable
  input.
- Do not add complexity for speculative, extremely unlikely race conditions or
  security edge cases. If you believe such complexity is necessary, first
  explain exactly what could go wrong, how likely it is, and how much
  additional code it would require. Proceed only after the user approves. Do
  not silently expand the scope of changes.
- Validate external data only once, at the entry boundary. Pass values of known
  types into internal code, and do not repeat defensive checks internally.
- Keep the main function focused on the normal flow. Put validation and
  implementation details in small helper functions below it.
- Write comments only for non-obvious constraints and counterintuitive
  behavior. Do not comment on self-explanatory code.
- Do not manually edit generated files. Change the source and regenerate them.
- Test the real implementation. Do not duplicate business logic in tests.
  Minimize the use of mocks.
- Do not prematurely extract functions that are used only once. Extract a
  function only when it will be reused, encapsulates truly complex logic, or
  represents a concept that can be clearly named.
- Prefer explicit Rust APIs and typed structs. Raw JSON is acceptable only at
  controlled patch/override boundaries, validated in Rust before use or persistence.

### Avoid overengineering and overvalidation

- A new check or limit must address a concrete correctness requirement,
  protocol constraint or resource failure. Explain what it protects and why
  its scope and threshold fit that requirement. A convenient round number,
  a typical workload or a hypothetical misuse is not sufficient justification.
  Prefer removing a redundant check or state transition over adding another
  fallback, exception list or compatibility layer around it.
- Long tasks are normal. Do not impose default whole-turn limits on cumulative
  tokens, tool calls, tool output, hook contributions or elapsed time merely
  to make a task finite. Optional budgets are disabled by default, represented
  explicitly (`None`), and enforced only when configured. Do not add arbitrary
  ceilings to user-selected budgets or fix an unjustified limit by raising it.
- Keep accounting separate from enforcement. Cumulative usage across requests
  is not the current context size; resending history must not trigger context
  compaction or task termination by itself. Base context decisions on the
  current request and the model's window. Do not reject histories or upstream
  catalogs solely for exceeding an arbitrary item count when the entries are
  otherwise usable and within the applicable resource constraints.
- Repeated calls, unchanged arguments and long waits do not prove lack of
  progress: polling may return new results each time. Do not enable heuristic
  loop termination by default. An opt-in detector must document what it
  actually observes and its false positives, rather than treating repetition
  as certain failure.
- Respect the producing platform's and protocol's valid inputs. Do not apply
  a narrower invented grammar to inherited environment variables or usable
  upstream fields, or duplicate validation already owned by the consuming
  API without an additional requirement. Follow the decoding-by-input-source
  rules below; unknown fields and unrelated bad entries must not invalidate
  otherwise usable persisted or upstream data.
- Keep limits that control actual retained bytes, concurrency, queued work or
  operation inactivity when justified by the resource they bound. Approval,
  identity, ownership, path containment and persistence integrity checks remain
  necessary. Removing overvalidation does not mean removing these contracts.
- When changing defaults, trace creation, activation and restoration as well
  as the settings UI. A historical snapshot must not silently retain an
  obsolete default where current configuration should govern; preserve
  explicit user choices and provide a way to clear optional limits. Cover the
  former failure with the real implementation, including valid workloads past
  the old threshold and enforcement of explicitly configured limits.

## Rules every change needs

- **Locks** a contained panic reaches do not poison. Every panic in the
  Agent unwinds on a contained thread, so the production code of every crate
  uses `parking_lot::{Mutex, RwLock, Condvar}`, never `std::sync::Mutex` or
  `RwLock`: a std lock poisoned by one panic fails every later caller, and a
  drop guard taking it while unwinding aborts the process (`cargo xtask
  check-locks`, outside tests and test support). Every critical section
  leaves its state consistent at any panic point: compute, then assign.
- **Paths** go through `hanafubuki-agent-foundation::paths`
  (`ResolvedPath`, `PathKey`), the only code that calls `fs::canonicalize`:
  `system()` for operating system calls, `native()` for anything a person,
  a model, a log line or a record reads, `key()` for every comparison. Never
  render `system()`, compare resolved `PathBuf`s directly or strip `\\?\`
  (`cargo xtask check-path-boundaries`, with its audited exceptions in
  `architecture/path-policy.toml`).
- **Processes** the Agent starts are the Agent's own: its `ExecutorManager`
  (`hanafubuki-agent-process`) reserves an owner before a spawn, mutates a
  process only with its exact receipt, and keeps owner, receipt and
  metadata until termination is confirmed; nothing is terminated and
  forgotten. Each Agent instance's processes belong to its owner group, a
  stop sweeps that group, and the groups a run leaves are recorded in
  `process-groups.json` and reaped at the next start. A host's processes are
  the host's ([Embedding the Agent](site/content/docs/embedding.en.mdx),
  "Start, on and off, shutdown").
- **Decoding by input source**: how strictly a value is decoded is decided
  by who produced it, not by its type. A request a host's frontend sends
  over IPC rejects unknown fields (`deny_unknown_fields`), and so does an
  integrity manifest we produce and check by digest; our persisted data
  (settings, history, memory, state files) ignores unknown fields, falls
  back per field and quarantines what it cannot use; external producers
  (model providers, MCP servers, the web) are read tolerantly, one bad item
  never failing the rest; model tool arguments are normalized against their
  schema ([Plugin rules](site/content/docs/plugin-rules.en.mdx), "Model tool
  arguments").
  `deny_unknown_fields` appears in production code only on a type listed in
  `architecture/strict-decoding-policy.toml` with its category and reason
  (`cargo xtask check-strict-decoding`). Approval, path containment and
  identities stay strict whatever the source.
- **Plugins** are kardia plugins that the kernel reaches only through the
  `hanafubuki-agent-contracts` registries; a registration is an effect of
  the calling plugin, removed when it stops; plugins return errors and never
  panic (`cargo xtask check-plugin-panics`); and the goldens pin what the
  model sees, so a model-visible change regenerates them on purpose
  ([Plugin rules](site/content/docs/plugin-rules.en.mdx)).
- **Tool names** use `ToolName` and its `flattened_alias()` for registered
  names, and the shared `flattened_tool_call_name(namespace, name)` for
  textual projections of returned or persisted calls. Never drop a namespace
  or hand-build a flattened name in a consumer. Dispatch keeps the exact
  `(namespace, name)` identity from the advertised plan; private model tools
  follow the same rule. See [Tool names](site/content/docs/plugin-rules.en.mdx#tool-names)
  for protocol fitting, diagnostics, history and internal reviewer requests.

## Agent Content Logging

Diagnostic logs, including raw wire bodies (`hanafubuki-agent-model-api`
`trace_wire_body`), may include wire/model content, reasoning, tool
arguments, and committed tool results only at `trace`, truncated to
`MAX_TRACE_CONTENT_BYTES` on a UTF-8 boundary by
`hanafubuki_agent_model_api::bounded_trace_content`, when the user explicitly
selects `trace` through the log level. Never log headers, credentials,
signing tokens, or approval-sensitive fields, or emit content at `debug` or
below. Do not insert diagnostic/raw wire records into conversation history.
Canonical conversation items, including tool calls and committed results,
are persisted through the typed Agent history contract independently of
diagnostic log level; this does not authorize persisting credentials or
approval-sensitive fields.

## Workspace

- Crates live in `crates/<name>/` and are named `hanafubuki-agent-<name>`,
  except the embedding facade, `hanafubuki-agent`. Repository tooling is the
  `xtask` crate, run as `cargo xtask <command>`.
- `version`, `edition`, `license`, `repository` and `rust-version` are set once
  in the root `[workspace.package]`. Internal dependencies are declared once in
  the root `[workspace.dependencies]` with both `path` and `version`, and
  members use them with `.workspace = true`.
- The edition stays 2021 and rustfmt keeps its defaults.
- Every crate but `xtask` is published: it has a `description` and no
  `publish = false`. The facade and the CLI take the repository's
  `README.md` as their `readme`.

## Site

The documentation site is `site/`, the one member of a Bun workspace at the
root (`package.json`, whose `packageManager` pins Bun, and `bun.lock`):
Fumadocs on TanStack Start, prerendered to static files and built for
GitHub Pages under `/hanafubuki-agent/` (`VITE_BASE_PATH`). It is zh-CN by
default with English: every page under `site/content/docs` is `x.mdx` plus
`x.en.mdx`, and `meta.json` and `meta.en.json` list the same slugs in the
same order (`i18n-content.test.ts`). Every heading carries an explicit
`[#id]`, the same in both languages, and links to another page's heading
use it (`/docs/<slug>#<id>`). The Agent's documentation is the site; the
repository keeps no other Markdown documents but this file and the README
(and temporary plans under `docs/`, one per active piece of work, removed
once the work is complete).

- `bun run site:dev|check|test|build|preview` run the site's scripts;
  `bun run format:site` formats `site/` and the root `package.json` and
  `.prettierrc.json` with prettier. Markdown is not formatted
  (`.prettierignore`).
- `site/src/lib/static-fn-cache.ts` puts Vite's base in front of the
  `/__tsr/` requests `@tanstack/start-static-server-functions` makes: the
  package asks the origin root for its prerendered results while the files
  are published under the prefix, so without it first loads under the base
  work but client-side navigation fails. It is the site's own middleware,
  so bumping that package needs nothing else.
- `.github/workflows/site.yml` checks and builds the site; `ci.yml` ignores
  the site's paths.

## Validation

Run from the repository root, selecting scope by the change's impact:

- `cargo fmt --all --check`
- `RUSTFLAGS="-D warnings" cargo check --workspace --all-targets --all-features`
- `cargo clippy --workspace --all-targets --all-features -- -D warnings` (an
  `#[allow]` names its `reason`)
- `cargo xtask check` (every repository check: dependencies and layers,
  source layout, module size, strict decoding, model-api context sections,
  path boundaries, locks, plugin panics, the third-party notices, the
  configuration reference)
- `cargo test --workspace --all-features`

These are the steps `.github/workflows/ci.yml` runs on Linux, Windows and
macOS.

- For site changes: `bun install --frozen-lockfile`, `bun run
  format:check:site`, `bun run site:check`, `bun run site:test` and
  `VITE_BASE_PATH=/hanafubuki-agent/ bun run site:build` (the steps
  `site.yml` runs), then check that every page was prerendered.

- For documentation-only changes, check the diff and referenced paths;
  builds and tests are unnecessary.
- Add meaningful tests for changed behavior/contracts, not tests mirroring
  reversible, low-impact edits. Once required checks pass, broaden or repeat
  only for new changes, failures, or unresolved concerns.
- Formatting, static checks, and tests are independent: a check must not
  format, and a test must not format or run static checks.
- Report exactly which validation commands ran and which relevant checks were
  skipped or blocked. Do not claim CI equivalence without reproducing the current
  workflow, or Windows or macOS coverage from Linux results.

### Releases

`cargo xtask version <patch|minor|major> [--dry-run]` raises
`[workspace.package].version` and every internal `[workspace.dependencies]`
requirement (and dependency snippets in `README.md` and the site's
`.mdx` pages when the requirement users write changes), and the SDKs'
own versions (`sdk/typescript/package.json`, `sdk/python/pyproject.toml`,
and the `clientInfo` literal each sends), then refreshes `Cargo.lock`. The
SDKs are published separately from the crates, so nothing in
`[workspace.dependencies]` reaches them; a bump that skipped them would ship
a client claiming a version the release does not have. Commit the
result; `cargo xtask tag [--push] [--dry-run]` then makes the annotated
`v<version>` tag on a clean `HEAD`. `cargo xtask update [--dry-run]` moves
every dependency to the newest version `Cargo.toml` allows; `cargo xtask lock
[--dry-run]` rewrites `Cargo.lock` from the manifests without upgrading what is
already locked. The tag starts `release.yml`
(crates.io, the binaries, the GitHub release); the checklist, the first
release's crates.io rate limit and how to resume a stopped release are in
[Releasing](site/content/docs/releasing.en.mdx). `about.toml` lists the licenses the
binary's dependencies may have; a dependency under another one fails the
release's `licenses` job until it is accepted there.

### Rust source and test layout

`cargo xtask check-source-layout` (part of `cargo xtask check`) enforces the
mechanical rules below; keep the rest in review.

- `lib.rs` holds docs, attributes, module declarations, and re-exports only
  (an inline module may serve as a re-export namespace; proc-macro entry
  points stay in `lib.rs`); types, functions, impls, constants, and macros
  live in named modules. A `mod.rs` may hold its own module's code.
- A module with production child modules is `foo/mod.rs`. A module whose only
  children are tests is `foo.rs` with `foo/tests.rs` or `foo/tests/mod.rs`; a
  multi-file test directory is rooted at `tests/mod.rs`.
- `src/` contains no `#[path]` attribute: the module tree is the directory tree.
- Snapshot files (`insta`) live in the `snapshots/` directory beside the tests
  that assert them; a `snapshots/` directory is not a module.
  Reviewed `.snap` baselines stay tracked. Pending snapshots go to
  `target/insta/` through `.cargo/config.toml` (`INSTA_PENDING_DIR`);
  `.snap.new`, `.snap.new.*` and `.pending-snap` artifacts are ignored.
- Re-exports name their items (`pub use module::{Item, Other};`); `src/` has no
  glob re-export (`pub use module::*;`) at any visibility.
- Production files contain no inline tests or `#[test]`; declare only an external
  `#[cfg(test)] mod tests;`.
- Private white-box tests belong in adjacent `src/<module>/tests.rs` or
  `src/<module>/tests/*.rs`; do not widen production visibility just to move tests.
- Public API, cross-crate, and architecture/dependency contracts belong in the
  owning crate's `tests/`. A single-file suite is `tests/<suite>.rs`; a
  multi-file suite is `tests/<suite>/main.rs` with plain `mod` children, and
  helpers shared by several suites live in `tests/support/mod.rs`, reached with
  `#[path = "../support/mod.rs"] mod support;`. Split large
  suites by behavior/invariant while preserving a shared white-box scope when
  private fixtures require it.
- Test helpers: private fixtures are a `fixtures` module inside a `tests`
  module; helpers other crates' tests use are a public `test_support` module
  gated by `#[cfg(any(test, feature = "test-support"))]`, enabled only from
  `[dev-dependencies]`. Test-only accessors to private state are `#[cfg(test)]`
  items beside that state.

### Module size

Module size is checked by `cargo xtask check-module-size` against
`architecture/module-size-policy.toml`. Counts are code lines, so comments
never count; `cargo xtask module-size-report` lists the largest files and
functions.


- Limits: 600 code lines for a production file, 900 for a test file, and 200
  for a production function. Test functions are not limited.
- A limit asks for a review, not a target. Split along responsibilities, never
  mechanically (`part1`/`part2`) or only to get under the number.
- A cohesive module over a limit (an exhaustive dispatch, a data table, a set
  of contract types) keeps an exception whose reason says why and whose
  `ceiling` is the size it was reviewed at. Growth past the ceiling fails, and
  an exception that no longer applies must be removed.
- Adding an exception or raising a ceiling is reported in the handoff, never
  done silently to get an unrelated change through. When a change pushes a
  module you were not asked to restructure over its limit, report it rather
  than refactoring it on the side.

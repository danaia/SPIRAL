# Agent Angi swarm and a Rust/Tauri implementation

Reviewed ANGI branch `os-updates` at commit `59763ac90ba9501d6f29f69b4f47e5da711cd090` on December 9, 2026. The local checkout matched the remote branch. This is a source review, not a live Pi or model-provider test. Source links below point to that fixed revision.

## What Agent Angi is

Agent Angi is ANGI's desktop development assistant. It offers Chat, a single agent, and a three-role development swarm scoped to the ANGI OS checkout or a selected project. The swarm is a workflow built around separate coding-agent sessions, not a model trained to act as a swarm. The default harness in the desktop is Pi Dev; OpenCode and Hermes are alternative harnesses. Pi and Hermes use the configured LM Studio connection in this implementation. [Workshop guide](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/docs/agent-swarm.md), [harness adapter](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/harnesses.py).

The orchestrator receives the brief and sends the builder an assignment. The builder edits the shared working directory and records builds and tests. The tester independently checks the same revision and submits verification. Agents end their turns while waiting for mail. Human feedback returns to the orchestrator and starts another iteration. The prompts prohibit roles from spawning more agents. [Role profiles](https://github.com/danaia/ANGI/tree/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/profiles).

```mermaid
flowchart LR
    U[User brief and feedback] --> O[Orchestrator]
    O -->|assignment| M[Durable mail]
    M --> B[Builder]
    B -->|build evidence and handoff| V[Verification runner]
    V -->|failure| B
    V --> T[Independent tester]
    T -->|verification| V
    V -->|verified revision| H[Human review and history]
    H --> U
```

## How the current implementation works

1. The desktop submits an OS or Project brief via its terminal integration. `session.py` validates the scope, creates a private run directory and manifest, snapshots a fixed acceptance plan when present, prepares the chosen harness, starts a Herdr server, and creates three panes. It starts orchestrator and builder immediately and defers the tester until its first assignment. The run is saved before agent startup so failures remain visible and resumable. [Session launcher](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/session.py), [scope validation](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/scope.py).
2. Herdr manages the persistent sessions and reports pane and agent state. Closing the client detaches it while the processes continue. A dispatcher protected by a file lock watches the run and submits queued messages only to the intended idle or done agent. It starts the deferred tester on demand. `mail.sqlite` records sender, recipient, body and delivery state. Delivery records submission, so a crash between submission and marking the row delivered can result in a duplicate. [Session and dispatcher](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/session.py), [mail implementation](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/messaging.py).
3. For Pi, `harnesses.py` creates an isolated `PI_CODING_AGENT_DIR`, writes an `angi` OpenAI-completions provider pointing to LM Studio, sets `PI_OFFLINE=1`, installs Herdr's Pi integration and copies ANGI's lookup and workflow checkpoint extensions. Role models come from saved selections with a fallback to the first available model. Pi starts with `--model angi/<model> --thinking off` and reads a generated role profile. OS swarm startup also uses `--no-approve`. The Herdr integration and extensions are important to observe before replacing this process interface. [Pi adapter](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/harnesses.py), [Pi extensions](https://github.com/danaia/ANGI/tree/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/profiles).
4. `agent check` records command results and associates evidence with a workspace revision. A declared web preview adds browser checks at desktop and mobile sizes, with optional expected text and a smoke script. A project may provide `.angi/acceptance.json`; its plan is captured at launch and the runner performs the planned checks. Otherwise the tester conducts independent checks. Results become ready for human review only when the verification matches the relevant current revision. The runner reports repeated failures and preserves logs. [Verification implementation](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/swarm_checks.py), [acceptance format and workflow](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/docs/agent-swarm.md).
5. The existing desktop uses Rust with Slint, with Python processes supplying agent services. History, provider configuration, scope, chat, questions and process monitoring are distributed across `apps/agent` and `crates/agx-gui`. Pi Chat uses a separate one-shot invocation with tools and extensions disabled; OpenCode has additional chat file and attachment capabilities. [Architecture notes](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/docs/code-structure.md), [alternate chat](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/chat_alternate.py).

## Proposed SPIRAL architecture

Use Tauri for the desktop shell and a Rust backend that owns runs, process supervision, persistence, verification and provider settings. The frontend displays projects, roles, messages, logs, questions, evidence and history through typed commands and events. Keep the engine independent of Tauri so it can be exercised without a webview.

For an initial parity milestone, retain Pi Dev and Herdr as external runtimes and implement a Rust adapter around their actual command and integration protocols. This preserves the existing agent execution and session behavior while the orchestration is translated. Package or discover compatible binaries explicitly per platform and verify their versions and licenses. Herdr is pinned to 0.9.5 in ANGI's deployment script, which downloads an ARM64 Linux binary. Pi and Herdr platform support, distribution terms, and integration behavior need verification before committing to a cross-platform release. [Deployment script](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/scripts/deploy-agent.sh), [bundled Herdr license](https://github.com/danaia/ANGI/blob/59763ac90ba9501d6f29f69b4f47e5da711cd090/apps/agent/LICENSE.herdr).

Suggested backend boundaries:

- **Run manager** validates project scope, creates a unique run, snapshots the brief and acceptance plan, owns lifecycle transitions, and restores runs after restart.
- **Harness adapter** prepares isolated Pi configuration, launches and reconnects sessions, normalizes role state and output, and exposes explicit errors. Preserve Pi session IDs and the per-run role profiles. Inspect and test Herdr's Pi integration before deciding whether Pi's native interface can replace Herdr.
- **Coordinator and mail** retain the three roles and SQLite-backed ordered messages. Track queued, submitted and acknowledged states where the runtime permits, with stable message IDs and recovery on restart. An external process submission cannot be made atomic with a SQLite commit, so define and test duplicate handling explicitly.
- **Verification engine** executes argument arrays in the project directory, captures output, terminates the process group on timeout, fingerprints the complete worktree using semantics equivalent to ANGI's `revision`, and binds build, test and browser evidence to that fingerprint. Preserve fixed-plan and independent-tester paths, browser bundle hashing and stale-result detection.
- **Desktop bridge** exposes narrow commands for creating, observing, iterating, attaching and stopping runs. Stream structured events and keep long-running work off the UI thread. Persist enough state to reconstruct the view after reopening the app.
- **Provider and secrets** store model and endpoint selections per account and role. Use the operating system credential store for actual secrets, validate endpoint availability, and avoid putting credentials in frontend state or logs.

The current role prompts and Pi extensions are behavior-bearing assets. Port and version them alongside the engine, including compaction recovery, lookup guard behavior, the OS-specific workflow and message conventions. Treat the ANGI OS update, privileged installation, desktop refresh, device paths and design system as ANGI-specific integrations. A general project mode can be implemented first; supporting ANGI OS mode requires its deployment and rollback machinery as a separate integration.

## Implementation sequence and acceptance

1. Capture a reference run on a provisioned ANGI device with Pi and LM Studio. Record sanitized manifests, process arguments, role transitions, mail ordering, session IDs, compaction, logs and verification records. Exercise detach, restart, provider failure and human iteration. Confirm actual Pi and Herdr versions and how their integration signals idle and completion.
2. Build the Rust engine and Tauri shell with project selection, provider configuration, run creation, role output and lifecycle controls. Launch the existing Pi/Herdr stack with equivalent isolated configuration. Verify that closing and reopening the UI reconnects to the same run and that stopping one run leaves others intact.
3. Port durable messaging and role profiles. Verify sequential delivery to the intended role, deferred tester startup, concurrent runs, restart recovery and duplicate-submission behavior. Test failure while the recipient is busy or awaiting input.
4. Port verification and history. Run a real fixture with a passing build and test, a failing test, a timeout, a changed worktree after success, and a browser preview at both viewports. Confirm only evidence for the current revision produces a review-ready result. Test fixed acceptance and independent tester workflows.
5. Add human questions, iteration, chat and optional provider alternatives after defining their intended parity. Compare behavior against the reference run and document platform-specific gaps. Run ANGI's relevant existing tests as behavioral references, including `scripts/test-agent-mail.py`, `scripts/test-agent-swarm-checks.py`, `scripts/test-agent-scope.py`, `scripts/test-pi-workflow-checkpoint.mjs` and `scripts/test-pi-lookup-guard.mjs`.

## Open decisions and risks

- The target operating systems and whether Pi and Herdr must be bundled are unspecified. Their supported platforms and packaging determine how portable the first release can be.
- Agent tools can execute commands and edit files with the user's privileges. Scope prompts guide behavior, but they are not a filesystem sandbox. Define the app's trust and execution model before offering untrusted projects or acceptance plans.
- The shared working tree can change during a check. Fingerprint before and after execution, reject stale evidence, and serialize conflicting verification or edits where needed.
- The current implementation relies on Herdr process and pane state, Linux-specific process handling, and Pi extensions. A direct Pi integration is a separate investigation; API equivalence and stable session recovery have not been established by this review.
- Desktop question routing in ANGI is documented for OpenCode. Determine the desired Pi question and approval experience through a live run before promising equivalent behavior.

## SPIRAL delegation timings

SPIRAL applies the same startup pattern as Agent Angi. The builder starts alongside the orchestrator and waits for its assignment without calling the model. The tester starts when its first assignment arrives. Pi runs with thinking off, and the delegate tool ends the current turn after the handoff reaches disk when called by itself. That avoids a follow-up model request to acknowledge the handoff.

The dispatcher checks the disk queue every 120 ms and asks Herdr for role states only while mail is pending. It sends in queue order to idle or done roles. Delivery failures with an uncertain outcome stay on disk for review so a retry cannot silently run the same task twice.

The live smoke test times a new Herdr session through the tester's report on the configured Qwen model. Its workload is a small file edit and an independent file check. ANGI's automatic acceptance runner, revision-bound evidence, and OS-specific source lookup and compaction extensions remain separate from this timing.

Two runs of the updated smoke test on the configured Qwen4 server completed in 14.88 and 12.56 seconds. Earlier SPIRAL runs of the same small edit and verification workflow took 16.15 and 19.11 seconds. These observations include model response time and are not a controlled side-by-side benchmark against a deployed ANGI system.

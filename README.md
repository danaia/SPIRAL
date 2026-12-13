# SPIRAL

SPIRAL is a standalone macOS and Linux desktop console for delegating a local coding task across Pi Dev agents in Herdr. The default model is `qwen/qwen4-35b-a3b` served by LM Studio at `http://100.102.192.7:1234/v1` over Tailscale.

## Run locally

Install Rust 1.94 or newer, Node.js with npm, the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/), [Pi Dev](https://pi.dev/), and [Herdr](https://herdr.dev/). Building from source also requires CMake, a C++ compiler, and libclang for the bundled Whisper runtime. The app discovers `pi` and `herdr` on its executable search path. Connect to the tailnet before starting a run.

```sh
npm ci
./start.sh
```

If the Rust compiler on `PATH` is too old, `start.sh` looks for a compatible installed rustup toolchain.

On macOS, `./start.sh` builds and opens `src-tauri/target/debug/bundle/macos/SPIRAL.app`. You can reopen that bundle from Finder or the Dock.

SPIRAL prefers the tools in `$XDG_DATA_HOME/spiral-runtime/node_modules/.bin`, using `~/.local/share` as the default data directory. To provide a dedicated Pi and Node.js runtime, run:

```sh
npm install --prefix "${XDG_DATA_HOME:-$HOME/.local/share}/spiral-runtime" --save-exact @earendil-works/pi-coding-agent@1.9.0 node@24.16.0
```

## Package for Ubuntu

With the Tauri CLI installed, run `npm ci` and then `cargo tauri build -- --locked` from the project root. The `.deb` is written to `src-tauri/target/release/bundle/deb/`. Install it with your package manager, then open **SPIRAL** from the app menu. The installed app embeds the interface and uses the available Pi and Herdr runtimes.

For a standalone executable, run `npm ci`, `npm run build`, and `cargo build --release --locked --manifest-path src-tauri/Cargo.toml`. The executable is at `src-tauri/target/release/spiral`.

Choose a trusted **Work folder**, enter a brief, then select **Start run**. All three agents work in that folder, and SPIRAL remembers the folder for the next run. The orchestrator delegates to the builder, the builder hands off to the tester, and the tester reports back. Select a role to see its terminal output or queue a follow-up. **Open Herdr** attaches an interactive terminal for prompts that need direct input. **Stop run** stops the current named Herdr server.

Each run uses a private Pi profile and a disk-backed handoff queue. The orchestrator and builder start together, and the tester starts on its first assignment. Pi runs with thinking off and skips the follow-up model call after a standalone handoff. Handoffs go to the intended role when it is idle or done. Herdr sessions survive closing SPIRAL, and queued handoffs resume when SPIRAL reopens. This version tracks one active run and uses terminal evidence from the tester for review. Agents run as the desktop user and can write to the chosen project.

Open **Code workspace** beside **History** to browse the current work folder and edit its text files in Monaco. Use **Save** or **Ctrl+S** to write edits to disk. The file tree and open file refresh as agents or other tools update the folder. If a file changes on disk while you have unsaved edits, the editor keeps your draft and offers **Reload from disk** to load the new version.

The [ANGI source review](docs/angie-agent-reverse-engineering.md) describes the reference workflow and its additional verification machinery.

The interface uses ANGI’s Pebble Line tokens and bundled Poppins fonts. The appearance selector follows the system by default and remembers an explicit Light or Dark choice.

Open **Models** to load local models or connect an OpenAI project API key. Assign a provider and model to each role, then save the selections for the next run. An existing `OPENAI_API_KEY` can be used by selecting **Connect OpenAI** with the key field empty. SPIRAL saves the selections locally and keeps entered keys in memory for this app session and the Herdr run that uses them. OpenAI roles send task context to OpenAI.

Select the microphone beneath the task or follow-up field to set up dictation. For offline English dictation, choose **Whisper Tiny English** (32 MB, faster) or **Whisper Base English** (60 MB, higher accuracy). **Download model** verifies and activates the selected model. A green dot by the microphone shows when dictation is ready. Models live in SPIRAL’s private app data directory at `${XDG_DATA_HOME:-$HOME/.local/share}/com.danaia.spiral/dictation-models/`. **Use OpenAI** accepts a project API key for the current session, a key connected in **Models**, or `OPENAI_API_KEY`. OpenAI dictation sends audio to OpenAI when transcription starts. You can switch models or providers from the **Dictation settings** button next to the microphone.

Both providers use the default microphone. On macOS, allow microphone access when prompted. On Linux, install PipeWire’s `pw-record` utility. The live waveform and timer show what SPIRAL is recording. Click the stop icon to finish recording and transcribe into the draft. During transcription, the stop icon cancels processing. Each recording is limited to three minutes and held in memory, with up to five minutes to retry a failed transcription.

New runs use the local model's advertised context limit and compact before filling it. SPIRAL keeps a rolling checkpoint for each role and recalls brief excerpts and outcomes from earlier runs in the same work folder. Recall is bounded, redacts common credential formats, and is shared as background with the models selected for that run. The Linux chimes use PipeWire's `pw-play`.

## Run profiles

Open **Skills** in Run setup to select one pack for the session, import or delete packs, or copy a prompt for creating one. Imported packs are selected automatically. Leave all packs unselected for a general run. Changes during a run apply to the next run; the current run keeps its snapshot. [Profile pack prompt](docs/profile-pack-prompt.md)

A ZIP needs a nonempty UTF-8 `AGENTS.md` at its root. It can also include `.spiral/HANDOFF.md`, `.spiral/MVP-ACCEPTANCE.md`, `.spiral/SKILLS.md`, `.spiral/roles/{orchestrator,builder,tester}.md`, and `.spiral/skills/<name>/SKILL.md`. Reimport a ZIP with the same filename to update that saved profile. SPIRAL saves a private copy of the selected documents with each new run. Pi gets the shared guidance and its own role file at startup and reads individual skill files as needed. Importing a profile leaves the work folder untouched. Selected instructions are sent to the models assigned to the run.

**Rust Vulkan 3D engine** is included from the [Qwen Rust engine pack](docs/SPIRAL-Qwen-Rust-Engine-Pack.zip). Choose the standalone engine repository as the Work folder. For a first task, enter “Establish the RTX 5090 Vulkan baseline (R3D-0001). Check GPU and Vulkan enumeration and run a time-bounded window probe if available. Stop after independent verification or a reported blocker.” The profile carries the later acceptance stages for rendering, navigation, UI and profiling. Its Tester keeps shell access for checks and has Pi's edit and write tools disabled. The completion badge reflects a Tester report linked to the current assignment. The required check results and worktree identity are recorded by the roles in their handoffs.

For Blender work, start the Blender Lab add-on on `127.0.0.1:9876` and enable **Work in live Blender** before starting a run. The builder can inspect and edit the live scene. The tester receives the scene inspection tool. Use the task brief to specify any file you want the builder to save.

Attach up to four PNG, JPEG, or WebP images per prompt using **Attach images…** or by pasting them into the task field. Images are sent as visual references to the selected role’s vision-capable model and can follow the assignment to later vision-enabled roles. SPIRAL keeps submitted attachments with the run. Strata must have its vision projector enabled and advertise image input in the model catalog.

## Outcome learning

With graph mode disabled, SPIRAL builds a local knowledge graph for each work folder from delivered handoffs. Task concepts link to builder approaches and tester outcomes. A linked verification adds positive reward, and a tester request for repair adds negative reward. After verification, choose **Worked** or **Didn’t work** to rate the result. Your rating replaces the automatic reward with a stronger signal. You can change it while that completion is current.

Select the brain icon beside **Models** to open **Project memory**. The drawer shows recent outcomes first for the active run’s work folder, or the folder selected in Run setup when no run is active. Expand an outcome to read its task and tester evidence. New outcomes and ratings appear while the drawer is open.

For each new brief or follow-up, SPIRAL ranks related approaches using term overlap and accumulated signed rewards. The receiving role sees up to one successful example and one failure with their reported evidence. The graph uses existing run history and saved feedback, so earlier runs with project metadata participate automatically. Learning happens locally. Retrieved excerpts accompany the prompt to its selected model.

### Live Dashboard and verified graph mode

Open **Dashboard** in the Run workspace to follow agent status, handoffs, checks, and learning events. Select a timeline event or graph node to inspect its recorded details. **Recent runs** replays up to ten instrumented runs for the selected work folder.

To enable verified learning, choose the project folder, open **Dashboard → Settings**, and add the checks the Tester can request. Checks execute in the work folder using the approved executable and arguments. For example, use the absolute path to Cargo with a check like this:

```json
[
  { "id": "test", "program": "/absolute/path/to/cargo", "args": ["test"] }
]
```

Enable graph mode and start a new run. The project needs a Git worktree with an initial commit. SPIRAL fingerprints tracked files, non-ignored files, and any additional source files listed in settings. For a runnable project, enable **Require a launcher check** and mark one approved check with `"launcher": true`.

For recall, enter the configured local model ID and a matching Hugging Face-format `tokenizer.json` path. SPIRAL snapshots this configuration at run start. Recall uses at most three lessons and 700 tokens, including its heading. Roles without a matching tokenizer receive no graph recall.

After verification, select the **Verified lesson candidate** event and write the generalized problem and approach under **Review lesson**. Approval lets another work folder retrieve that wording only with the same supported profile and exact dependency versions. The Vue/Flask pilot reads Vue and Pinia from `package-lock.json` or `bun.lock`, and Flask from an exact pin in `requirements.txt`. The Rust/Vulkan pilot reads bindings from `Cargo.lock` and the exact SDK version from settings. Unknown versions or ambiguous profiles keep the lesson private. The Dashboard can revoke sharing or archive a superseded lesson while retaining its evidence. A rejected outcome removes that lesson from recall.

The graph uses plain-English recall while the GlyphChain format is evaluated. To rerun the synthetic index benchmark, run `cargo test --locked --manifest-path src-tauri/Cargo.toml indexed_retrieval_benchmark -- --ignored --nocapture`.

## Guidance and adaptive learning

Open **Models → Sign in with ChatGPT**. Complete sign-in in your browser, return to SPIRAL, choose a **Guidance model** such as Astra if listed and select **Save models**. You can also load the local catalog or connect an OpenAI API key. The browser connection uses Pi's ChatGPT/Codex provider for guidance only. It requires the Pi Node installation described above, a browser on this computer and an available localhost port 1455. Pi keeps its renewable credential under the app's private `guidance/auth.json`. **Sign out** removes that connection. The three agent model choices and dictation remain separate.

Guidance defaults to off. The choice applies to new graph-enabled runs across work folders. Turn on verified learning for each trusted project under **Dashboard → Settings** and configure approved checks. Use a matching local tokenizer for recall. Changing models during a run affects the next run. An unavailable selected model at startup requires reconnecting or selecting Off.

The Tester can return work for a failed check or a specific unmet requirement with an observation and expected result. SPIRAL asks the advisor once on the second assignment with a nonzero check exit, sending bounded, redacted excerpts of both failures and the latest approach. These excerpts can still contain sensitive project text. The advisor has no tools. If it times out or cannot answer, the Builder continues without advice. The same checks must pass. After three repair rounds, review the blocker and send a follow-up. Passing assignments are preserved until a new user task.

The Dashboard shows project totals and links to the selected task's evidence. First pass and after repair count verified tasks recorded since the upgrade. A recall event alone earns no credit. See the [learning plan and evaluation protocol](docs/learning-plan.md).

# SPIRAL

**Your coding agents can remember what worked last time.** SPIRAL is a desktop app for macOS and Linux that coordinates three Pi agents in Herdr. With project memory on by default, each verified fix can give the next run a head start.

```mermaid
flowchart LR
    A["Run 1<br/>CSV exports break on commas"] --> B["Builder<br/>Quotes CSV fields"]
    B --> C["Tester<br/>Regression test passes"]
    C --> D[("Project memory<br/>Fix + test evidence")]
    D --> E["Later run<br/>Recall the fix for a similar export"]
```

For example, when you add a second export, a local agent can recall the earlier fix and test a name like `Smith, Jo` before shipping. The new code still has to pass its own checks.

Open **Project memory** to see the evidence and rate what worked. **Learn from last change** can also capture edits made outside SPIRAL as unverified notes. Learning happens through recall and leaves model weights unchanged.

## Start SPIRAL

On both platforms, run **`./start.sh`** from the SPIRAL folder. For the first launch, follow the setup for your system, then run the shared commands below.

### Mac

Install the command line tools, then use [Homebrew](https://brew.sh/) for Node.js and CMake.

```sh
xcode-select --install
```

Once the installer finishes, run `brew install node cmake`.

### Linux (Ubuntu or Debian)

```sh
sudo apt update
sudo apt install git rsync curl wget file build-essential pkg-config cmake clang libclang-dev \
  libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev pipewire-bin
```

Install [Node.js LTS with npm](https://nodejs.org/). For other distributions, follow [Tauri’s Linux setup](https://v2.tauri.app/start/prerequisites/#linux) and install Git, rsync, CMake, Clang and libclang. PipeWire provides optional dictation and chimes.

### First launch on either system

Install [Rust 1.94 or newer](https://rustup.rs/), [Pi Dev](https://pi.dev/) and [Herdr](https://herdr.dev/). Make sure your terminal can find `pi` and `herdr`. Clone or download the repository, then run these commands from the SPIRAL folder.

```sh
npm ci
./start.sh
```

The first build can take a few minutes. On Mac, the script opens `src-tauri/target/debug/bundle/macos/SPIRAL.app`. On Linux, it runs the app directly from the terminal. **Next time, just run `./start.sh`.**

<details>
<summary>Optional runtime, Linux graphics and Ubuntu packaging</summary>

If the Rust compiler on `PATH` is too old, `start.sh` looks for a compatible installed rustup toolchain.

On Linux with the NVIDIA kernel module loaded, SPIRAL defaults to CPU painting in WebKitGTK to avoid a driver crash during live terminal updates. This leaves model acceleration unchanged. To test GPU painting after a driver update, run `WEBKIT_SKIA_ENABLE_CPU_RENDERING=0 ./start.sh`.

SPIRAL prefers the tools in `$XDG_DATA_HOME/spiral-runtime/node_modules/.bin`, using `~/.local/share` as the default data directory. To provide a dedicated Pi and Node.js runtime, run:

```sh
npm install --prefix "${XDG_DATA_HOME:-$HOME/.local/share}/spiral-runtime" --save-exact @earendil-works/pi-coding-agent@1.9.0 node@24.16.0
```

#### Package for Ubuntu

With the Tauri CLI installed, run `npm ci` and then `cargo tauri build -- --locked` from the project root. The `.deb` is written to `src-tauri/target/release/bundle/deb/`. Install it with your package manager, then open **SPIRAL** from the app menu. The installed app embeds the interface and uses the available Pi and Herdr runtimes.

For a standalone executable, run `npm ci`, `npm run build`, and `cargo build --release --locked --manifest-path src-tauri/Cargo.toml`. The executable is at `src-tauri/target/release/spiral`.

</details>

## Start your first run

Open **Models** to choose a provider. The default model is `qwen/qwen4-35b-a3b` served locally at `http://127.0.0.1:1234/v1`. If your server runs elsewhere, enter its URL under **Model endpoint** or choose another provider.

Choose a trusted **Work folder**, enter a brief, then select **Start run**. All three agents work in that folder, and SPIRAL remembers the folder for the next run. The orchestrator delegates to the builder, the builder hands off to the tester, and the tester reports back. Select a role to see its terminal output or queue a follow-up. **Open Herdr** attaches an interactive terminal for prompts that need direct input. **Stop run** stops the current named Herdr server.

For websites, select **Launch website** once and leave the server terminal open. **Open live site** reuses the running server. Follow-up prompts edit the same files, so a development server such as Vite can update the open page automatically. Keep the server in the foreground in `start.sh` and print its local URL. Stop it with Ctrl+C in its terminal.

Each run uses a private Pi profile and a disk-backed handoff queue. The orchestrator and builder start together, and the tester starts on its first assignment. Pi runs with thinking off and skips the follow-up model call after a standalone handoff. Handoffs go to the intended role when it is idle or done. Herdr sessions survive closing SPIRAL, and queued handoffs resume when SPIRAL reopens. This version tracks one active run and uses terminal evidence from the tester for review. Agents run as the desktop user and can write to the chosen project.

Open **Code workspace** beside **History** to browse the current work folder and edit its text files in Monaco. Use **Save** or **Ctrl+S** to write edits to disk. The file tree and open file refresh as agents or other tools update the folder. If a file changes on disk while you have unsaved edits, the editor keeps your draft and offers **Reload from disk** to load the new version.

The [ANGI source review](docs/angie-agent-reverse-engineering.md) describes the reference workflow and its additional verification machinery.

The interface uses ANGI’s Pebble Line tokens and bundled Poppins fonts. The appearance selector follows the system by default and remembers an explicit Light or Dark choice.

Open **Models** to load local models or connect an OpenAI project API key. Assign a provider and model to each role, then save the selections for the next run. An existing `OPENAI_API_KEY` can be used by selecting **Connect OpenAI** with the key field empty. SPIRAL saves the selections locally and keeps entered keys in memory for this app session and the Herdr run that uses them. OpenAI roles send task context to OpenAI.

Select the microphone beneath the task or follow-up field to set up dictation. For offline English dictation, choose **Whisper Tiny English** (32 MB, faster) or **Whisper Base English** (60 MB, higher accuracy). **Download model** verifies and activates the selected model. A green dot by the microphone shows when dictation is ready. Models live in SPIRAL’s private app data directory at `${XDG_DATA_HOME:-$HOME/.local/share}/org.spiralapp.spiral/dictation-models/`. **Use OpenAI** accepts a project API key for the current session, a key connected in **Models**, or `OPENAI_API_KEY`. OpenAI dictation sends audio to OpenAI when transcription starts. You can switch models or providers from the **Dictation settings** button next to the microphone.

Both providers use the default microphone. On macOS, allow microphone access when prompted. On Linux, install PipeWire’s `pw-record` utility. The live waveform and timer show what SPIRAL is recording. Click the stop icon to finish recording and transcribe into the draft. During transcription, the stop icon cancels processing. Each recording is limited to three minutes and held in memory, with up to five minutes to retry a failed transcription.

New runs use the local model's advertised context limit and compact before filling it. SPIRAL keeps a rolling checkpoint for each role and recalls brief excerpts and outcomes from earlier runs in the same work folder. Recall is bounded, redacts common credential formats, and is shared as background with the models selected for that run. The Linux chimes use PipeWire's `pw-play`.

## Run profiles

Open **Skills** in Run setup to select one pack for the session, import or delete packs, or copy a prompt for creating one. Imported packs are selected automatically. Leave all packs unselected for a general run. Changes during a run apply to the next run; the current run keeps its snapshot. [Profile pack prompt](docs/profile-pack-prompt.md)

A ZIP needs a nonempty UTF-8 `AGENTS.md` at its root. It can also include `.spiral/HANDOFF.md`, `.spiral/MVP-ACCEPTANCE.md`, `.spiral/SKILLS.md`, `.spiral/roles/{orchestrator,builder,tester}.md`, and `.spiral/skills/<name>/SKILL.md`. Reimport a ZIP with the same filename to update that saved profile. SPIRAL saves a private copy of the selected documents with each new run. Pi gets the shared guidance and its own role file at startup and reads individual skill files as needed. Importing a profile leaves the work folder untouched. Selected instructions are sent to the models assigned to the run.

**Rust Vulkan 3D engine** is included from the [Qwen Rust engine pack](docs/SPIRAL-Qwen-Rust-Engine-Pack.zip). Choose the standalone engine repository as the Work folder. For a first task, enter “Establish the RTX 5090 Vulkan baseline (R3D-0001). Check GPU and Vulkan enumeration and run a time-bounded window probe if available. Stop after independent verification or a reported blocker.” The profile carries the later acceptance stages for rendering, navigation, UI and profiling. Its Tester keeps shell access for checks and has Pi's edit and write tools disabled. The completion badge reflects a Tester report linked to the current assignment. The required check results and worktree identity are recorded by the roles in their handoffs.

For Blender work, start the Blender Lab add-on on `127.0.0.1:9876` and enable **Work in live Blender** before starting a run. The builder can inspect and edit the live scene. The tester receives the scene inspection tool. Use the task brief to specify any file you want the builder to save.

Use the media icon beside the microphone to attach up to four images (PNG, JPEG, WebP, 5 MB each) or videos (MOV, MP4, M4V) per prompt. You can also paste images into the task field.

Video requires FFmpeg with ffprobe (`brew install ffmpeg` on macOS or `sudo apt install ffmpeg` on Ubuntu). SPIRAL reads the file in place and samples up to nine frames across the clip into one JPEG. Brief events can be missed. With a local Whisper model active in Dictation, SPIRAL also attempts English transcription of the first minute. Hover over a draft thumbnail to review timing and transcript details. Sending includes the sheet, timestamps and any transcript in the run and passes them to the selected model. SPIRAL does not cache the movie, extracted audio or individual frames.

Images are sent as visual references to the selected role’s vision-capable model and can follow the assignment to later vision-enabled roles. SPIRAL keeps submitted attachments with the run. Strata must have its vision projector enabled and advertise image input in the model catalog.

## Outcome learning

SPIRAL learns from verified results by default. Each project links the task, builder’s approach, tester’s results and subsequent feedback. Choose **Worked** or **Didn’t work** to rate a completed task. Rejected lessons stay out of future suggestions.

Select the brain icon beside **Models** to open **Project memory**. The drawer shows recent outcomes first for the active run’s work folder, or the folder selected in Run setup when no run is active. Expand an outcome to read its task and tester evidence. New outcomes and ratings appear while the drawer is open.

The project history shows agent reports. The verified lesson library is separate. Only matching, verified lessons can be sent back to local agents. A report alone cannot create a verified lesson.

### Live Dashboard and verified graph mode

Open **Dashboard** in the Run workspace to follow agent status, handoffs, checks, and learning events. Select a timeline event or graph node to inspect its recorded details. **Recent runs** replays up to ten instrumented runs for the selected work folder.

Use **Run setup → Learn from last change** after another tool or model edits the selected project. SPIRAL compares pending source edits (including staged and new files) with HEAD. With no pending source edits it uses the latest commit touching this folder. Before the first commit it compares against the latest eligible SPIRAL checkpoint. Without either baseline it cannot reconstruct a change.

Confirm the first configured local agent model and its endpoint before sending excerpts. These can contain private code even after secret filtering. Large changes are sampled across up to 32 source files and 24,000 characters. **Project memory** shows the resulting note as unverified. Local agents can recall a matching note for this folder while memory is on. This leaves model weights and project files unchanged.

Every new folder starts with **Memory on** in Run setup. Select that button to change this folder’s settings. Pauses, custom test commands and model restrictions stay with the folder where you set them. The guidance model in Models applies across projects. SPIRAL creates a local Git repository when you start a run outside an existing worktree. It reuses a parent repository and leaves files unstaged and uncommitted. No initial commit is required. Pausing learning in **Dashboard → Settings → Learning** keeps future runs in History but out of recall and verification.

By default SPIRAL observes supported checks run by the tester. Examples include `npm test`, `npm run build`, `node verify.mjs`, `python3 -m unittest`, `pytest`, `cargo test`, `go test` and `swift test`. Use one test per command. SPIRAL also accepts a literal absolute `cd` into the same project followed by `&&` and a test, and optional trailing `2>&1`. Pipes, extra commands and other redirects do not qualify. Each recorded test must pass on the current assignment and project files. Running a different test cannot clear a failure. A passing build alone cannot establish that the app looks or behaves as requested. The tester should check those requirements separately.

For automatic checks on recognized browser graphics tasks such as Three.js or WebGPU, SPIRAL asks for a browser test. Check nonblank rendering, controls and console errors in the browser. Print `SPIRAL_RENDER <backend> <width>x<height>` at the end of successful output. For a benchmark, append the measured duration in seconds, average FPS and p95 frame time in milliseconds. The verifier checks the reported values against targets it recognizes in the task and compares the duration to elapsed test time. It relies on the test to report honest measurements. Custom approved tests remain under the project owner's control.

An unverified tester handoff appears as **Verification blocked**. It cannot create a verified lesson. A second blocked assignment on the same task also qualifies for the single advisor consultation, using short redacted excerpts of the blockers. Repeating a report on one assignment does not qualify. These changes apply to newly started runs because existing Pi sessions retain their loaded extensions.

For other commands, select **Choose specific tests instead** and **Add test**. Give each test a unique name, enter the full program path and add each input separately. SPIRAL can run these commands directly in the project folder, so only approve commands you trust. Selecting this option replaces automatic test capture with the required tests.

Under **AI help**, G1 sends compact lessons to local agents by default. Enter a model name to limit lessons to one model. For regular text, provide that model’s matching `tokenizer.json` file.

To start fresh, stop the run, wait for pending checks and guidance, then choose **Dashboard → Settings → All memory → Clear all memory**. Type `CLEAR` and confirm. This resets learning for all projects on this computer, including shared lessons, learning feedback, graph evidence, dashboard replay and AI summaries. History retains raw run records and checkpoints for restore. SPIRAL excludes these runs from recall and re-import. This is a learning reset, not secure file erasure. Project files, approved checks, settings, profiles and connected accounts stay intact.

After verification, select the **Verified lesson candidate** event and write the generalized problem and approach under **Review lesson**. Approval lets another work folder retrieve that wording only with the same supported profile and exact dependency versions. The Vue/Flask pilot reads Vue and Pinia from `package-lock.json` or `bun.lock`, and Flask from an exact pin in `requirements.txt`. The Rust/Vulkan pilot reads bindings from `Cargo.lock` and the exact SDK version from settings. Unknown versions or ambiguous profiles keep the lesson private. The Dashboard can revoke sharing or archive a superseded lesson while retaining its evidence. A rejected outcome removes that lesson from recall.

The graph uses plain-English recall while the GlyphChain format is evaluated. To rerun the synthetic index benchmark, run `cargo test --locked --manifest-path src-tauri/Cargo.toml indexed_retrieval_benchmark -- --ignored --nocapture`.

## Guidance and adaptive learning

Open **Models → Sign in with ChatGPT**. Complete sign-in in your browser, return to SPIRAL, choose a **Guidance model** such as Astra if listed and select **Save models**. You can also load the local catalog or connect an OpenAI API key. The browser connection uses Pi's ChatGPT/Codex provider for guidance only. It requires the Pi Node installation described above, a browser on this computer and an available localhost port 1455. Pi keeps its renewable credential under the app's private `guidance/auth.json`. **Sign out** removes that connection. The three agent model choices and dictation remain separate.

Guidance defaults to **Automatic**. When signed in, SPIRAL prefers Astra 6.3 (`gpt-6.3-astra`), then another listed Astra model, then another available ChatGPT model. It refreshes the ChatGPT catalog when you open Models, sign in, or start a run with ChatGPT guidance. Select **Refresh models** to check again. If the catalog is offline, Models labels the saved list. A saved model choice takes priority. Automatic mode does not use paid API keys. Without an available ChatGPT model, the run continues without an advisor. You can turn off guidance in Models. Changes apply to the next run.

The Tester can return work for a failed check or a specific unmet requirement with an observation and expected result. SPIRAL asks the advisor once on the second separate assignment with a failed check or a documented unmet requirement, sending bounded, redacted excerpts of both failures and the latest approach. These excerpts can still contain sensitive project text. The advisor has no tools. If it times out or cannot answer, the Builder continues without advice. The same checks must pass. After three repair rounds, review the blocker and send a follow-up. Passing assignments are preserved until a new user task.

The Dashboard shows project totals and links to the selected task's evidence. First pass and after repair count verified tasks recorded since the upgrade. A recall event alone earns no credit. See the [learning plan and evaluation protocol](docs/learning-plan.md).

## Global learning and G1

**Dashboard → Global learning** works without selecting a project. The view is for the owner of this device. It includes private entries, project and state filters, check names, daily verification and recall counts, and the G1 representation. Viewing this library does not expand the scope of any agent's recall. Project identifiers include a short path hash. Older entries without a recorded name use the hash alone.

**Generate from verified lessons** shows the first local agent model and its endpoint before sending any data. Generation is opt-in. It sends redacted excerpts from verified lessons across projects, check IDs and recall status to that endpoint. A local model can run on another computer. The current summary is cached by evidence revision and must be regenerated after changes. No summary goes into agent memory. Treat its interpretation separately from the measured counts.

In **Dashboard → Settings**, experimental G1 recall encodes a verified problem and approach as an ASCII JSON pair with a version prefix. The runtime checks the round trip and may use an explicitly marked excerpt for oversized records. Leave the model name blank for all local agents. Without a tokenizer, G1 uses a 700-byte cap suitable for byte-level models. This is not a measured token count. English recall still requires a tokenizer. G1 blocks count prompt inclusions by role, while recall events count selected lessons.

The opt-in Rust integration test `daylist_recall` uses a disposable, clean Daylist Git checkout with dependencies installed, Pi, Herdr and a local model server at `http://127.0.0.1:1234/v1`. Set DAYLIST_SAMPLE to the checkout and DAYLIST_LAB to a new directory path. Run the ignored test once to teach and recall a random label. For a comparison, set DAYLIST_TRANSFER=cold with a separate new lab, save the resulting app.py and restore the clean baseline. Then use DAYLIST_TRANSFER=warm with the original lab. Both transfer runs change app.py. The test `summarize_daylist` generates the local summary in the original lab.

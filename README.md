# SPIRAL

SPIRAL is a standalone Linux desktop console for delegating a local coding task across Pi Dev agents in Herdr. The default model is `qwen/qwen4-35b-a3b` served by LM Studio at `http://100.102.192.7:1234/v1` over Tailscale.

## Run locally

Install Rust, the [Tauri Linux prerequisites](https://v2.tauri.app/start/prerequisites/), [Pi Dev](https://pi.dev/), and [Herdr](https://herdr.dev/). The app discovers `pi` and `herdr` on its executable search path. Connect to the tailnet before starting a run.

```sh
./start.sh
```

SPIRAL prefers the tools in `$XDG_DATA_HOME/spiral-runtime/node_modules/.bin`, using `~/.local/share` as the default data directory. To provide a dedicated Pi and Node.js runtime, run:

```sh
npm install --prefix "${XDG_DATA_HOME:-$HOME/.local/share}/spiral-runtime" --save-exact @earendil-works/pi-coding-agent@1.9.0 node@24.16.0
```

## Package for Ubuntu

With the Tauri CLI installed, run `cargo tauri build -- --locked` from the project root. The `.deb` is written to `src-tauri/target/release/bundle/deb/`. Install it with your package manager, then open **SPIRAL** from the app menu. The installed app embeds the interface and uses the available Pi and Herdr runtimes.

For a standalone executable, run `cargo build --release --locked --manifest-path src-tauri/Cargo.toml`. The executable is at `src-tauri/target/release/spiral`.

Choose a trusted **Work folder**, enter a brief, then select **Start run**. All three agents work in that folder, and SPIRAL remembers the folder for the next run. The orchestrator delegates to the builder, the builder hands off to the tester, and the tester reports back. Select a role to see its terminal output or queue a follow-up. **Open Herdr** attaches an interactive terminal for prompts that need direct input. **Stop run** stops the current named Herdr server.

Each run uses a private Pi profile and a disk-backed handoff queue. The orchestrator and builder start together, and the tester starts on its first assignment. Pi runs with thinking off and skips the follow-up model call after a standalone handoff. Handoffs go to the intended role when it is idle or done. Herdr sessions survive closing SPIRAL, and queued handoffs resume when SPIRAL reopens. This version tracks one active run and uses terminal evidence from the tester for review. Agents run as the desktop user and can write to the chosen project.

The [ANGI source review](docs/angie-agent-reverse-engineering.md) describes the reference workflow and its additional verification machinery.

The interface uses ANGI’s Pebble Line tokens and bundled Poppins fonts. The appearance selector follows the system by default and remembers an explicit Light or Dark choice.

Open **Models** to load local models or connect an OpenAI project API key. Assign a provider and model to each role, then save the selections for the next run. An existing `OPENAI_API_KEY` can be used by selecting **Connect OpenAI** with the key field empty. SPIRAL saves the selections locally and keeps entered keys in memory for this app session and the Herdr run that uses them. OpenAI roles send task context to OpenAI.

New runs use the local model's advertised context limit and compact before filling it. SPIRAL keeps a rolling checkpoint for each role and recalls brief excerpts and outcomes from earlier runs in the same work folder. Recall is bounded, redacts common credential formats, and is shared as background with the models selected for that run. The Linux chimes use PipeWire's `pw-play`.

## Run profiles

**General Programming** uses SPIRAL’s standard workflow without profile-specific instructions, roles, or skills. **Vue 3 / Pinia / Flask / Bun** includes role guidance and skills for Vue clients and Flask APIs. [Vue 3 / Pinia / Flask / Bun pack](docs/SPIRAL-Qwen-Vue3-Pinia-Flask-Bun-Pack.zip)

Use the searchable **Run profiles** dropdown in Run setup to select any combination of profiles. **Import ZIPs…** accepts multiple trusted ZIPs at once and selects them for the next run. SPIRAL remembers the library and your selection. Leave all profiles unchecked for a general run. Open **Pack prompt** to view or download the Markdown prompt for asking an AI agent to generate a compatible ZIP. [Profile pack prompt](docs/profile-pack-prompt.md)

A ZIP needs a nonempty UTF-8 `AGENTS.md` at its root. It can also include `.spiral/HANDOFF.md`, `.spiral/MVP-ACCEPTANCE.md`, `.spiral/SKILLS.md`, `.spiral/roles/{orchestrator,builder,tester}.md`, and `.spiral/skills/<name>/SKILL.md`. Reimport a ZIP with the same filename to update that saved profile. SPIRAL saves a private copy of the selected documents with each new run. Pi gets the shared guidance and its own role file at startup and reads individual skill files as needed. Importing a profile leaves the work folder untouched. Selected instructions are sent to the models assigned to the run.

**Rust Vulkan 3D engine** is included from the [Qwen Rust engine pack](docs/SPIRAL-Qwen-Rust-Engine-Pack.zip). Choose the standalone engine repository as the Work folder. For a first task, enter “Establish the RTX 5090 Vulkan baseline (R3D-0001). Check GPU and Vulkan enumeration and run a time-bounded window probe if available. Stop after independent verification or a reported blocker.” The profile carries the later acceptance stages for rendering, navigation, UI and profiling. Its Tester keeps shell access for checks and has Pi's edit and write tools disabled. The completion badge reflects a Tester report linked to the current assignment. The required check results and worktree identity are recorded by the roles in their handoffs.

For Blender work, start the Blender Lab add-on on `127.0.0.1:9876` and enable **Work in live Blender** before starting a run. The builder can inspect and edit the live scene. The tester receives the scene inspection tool. Use the task brief to specify any file you want the builder to save.

Attach up to four PNG, JPEG, or WebP images per prompt using **Attach images…** or by pasting them into the task field. Images are sent as visual references to the selected role’s vision-capable model and can follow the assignment to later vision-enabled roles. SPIRAL keeps submitted attachments with the run. Strata must have its vision projector enabled and advertise image input in the model catalog.

## Outcome learning

SPIRAL builds a local knowledge graph for each work folder from delivered handoffs. Task concepts link to builder approaches and tester outcomes. A linked verification adds positive reward, and a tester request for repair adds negative reward. After verification, choose **Worked** or **Didn’t work** to rate the result. Your rating replaces the automatic reward with a stronger signal. You can change it while that completion is current.

For each new brief or follow-up, SPIRAL ranks related approaches using term overlap and accumulated signed rewards. The receiving role sees up to one successful example and one failure with their reported evidence. The graph uses existing run history and saved feedback, so earlier runs with project metadata participate automatically. Learning happens locally. Retrieved excerpts accompany the prompt to its selected model.

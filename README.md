# SPIRAL

SPIRAL is a standalone Linux desktop console for delegating a local coding task across Pi Dev agents in Herdr. The default model is `qwen/qwen4-35b-a3b` served by LM Studio at `http://100.102.192.7:1234/v1` over Tailscale.

## Run locally

Install Rust, the [Tauri Linux prerequisites](https://v2.tauri.app/start/prerequisites/), [Pi Dev](https://pi.dev/), and [Herdr](https://herdr.dev/). The app discovers `pi` and `herdr` on its executable search path. Connect to the tailnet before starting a run.

```sh
./start.sh
```

Build an executable with `cargo build --release --manifest-path src-tauri/Cargo.toml`. The executable is created at `src-tauri/target/release/spiral`. It embeds the interface and needs no frontend server or ANGI checkout. Pi and Herdr are external runtime dependencies.

Choose a trusted **Work folder**, enter a brief, then select **Start run**. All three agents work in that folder, and SPIRAL remembers the folder for the next run. The orchestrator delegates to the builder, the builder hands off to the tester, and the tester reports back. Select a role to see its terminal output or queue a follow-up. **Open Herdr** attaches an interactive terminal for prompts that need direct input. **Stop run** stops the current named Herdr server.

Each run uses a private Pi profile and a disk-backed handoff queue. The orchestrator and builder start together, and the tester starts on its first assignment. Pi runs with thinking off and skips the follow-up model call after a standalone handoff. Handoffs go to the intended role when it is idle or done. Herdr sessions survive closing SPIRAL, and queued handoffs resume when SPIRAL reopens. This version tracks one active run and uses terminal evidence from the tester for review. Agents run as the desktop user and can write to the chosen project.

The [ANGI source review](docs/angie-agent-reverse-engineering.md) describes the reference workflow and its additional verification machinery.

The interface uses ANGI’s Pebble Line tokens and bundled Poppins fonts. The appearance selector follows the system by default and remembers an explicit Light or Dark choice.

Open **Models** to load local models or connect an OpenAI project API key. Assign a provider and model to each role, then save the selections for the next run. An existing `OPENAI_API_KEY` can be used by selecting **Connect OpenAI** with the key field empty. SPIRAL saves the selections locally and keeps entered keys in memory for this app session and the Herdr run that uses them. OpenAI roles send task context to OpenAI.

New runs use the local model's advertised context limit and compact before filling it. SPIRAL keeps a rolling checkpoint for each role and recalls brief excerpts and outcomes from earlier runs in the same work folder. Recall is bounded, redacts common credential formats, and is shared as background with the models selected for that run. The Linux chimes use PipeWire's `pw-play`.

For Blender work, start the Blender Lab add-on on `127.0.0.1:9876` and enable **Work in live Blender** before starting a run. The builder can inspect and edit the live scene. The tester receives the scene inspection tool. Use the task brief to specify any file you want the builder to save.

Attach up to four PNG, JPEG, or WebP images per prompt using **Attach images…** or by pasting them into the task field. Images are sent as visual references to the selected role’s vision-capable model and can follow the assignment to later vision-enabled roles. SPIRAL keeps submitted attachments with the run. Strata must have its vision projector enabled and advertise image input in the model catalog.

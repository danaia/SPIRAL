# Porting a Three.js WebGL scene to Bevy on NVIDIA Vulkan

Use this guide when a browser scene is the behavioral reference and the deliverable is a standalone Rust desktop application. The BIT first-person particle scene is the worked example. Its most important design decision came *after* the first native port. At 200,000 particles, the CPU collision step alone took about 278 ms. Changing the graphics backend had left the expensive part of the frame in the same place. The successful revision moved simulation, visibility and draw preparation together onto Bevy’s Vulkan device. Other scenes may spend most of their frame in a different subsystem.

The original [porting pack](../paks/SPIRAL-ThreeJS-to-Bevy-Rust-NVIDIA-Vulkan-Qwen-Skills-Pack.zip) contains the staged acceptance criteria under `.spiral/MVP-ACCEPTANCE.md`. The [particle architecture record](GPU-PARTICLE-ARCHITECTURE.md) preserves the implementation, measurements and known limits. Use those measurements as a reference for this scene on the RTX 5090. Establish a fresh baseline for each new port.

## 1. Make the browser scene reproducible

Run the original application from its lockfile. Trace one frame from input to simulation to rendering, including DOM controls and any work done outside the animation callback. Inventory the camera and projection, scene hierarchy, assets, generated geometry, materials, custom GLSL, render targets and post-processing order. Record asset paths, units, color spaces, texture settings and which values the user can change at runtime. Save the source revision and the exact launch command.

Choose a short replay that starts from known state. Fix the viewport, device pixel ratio, camera pose, seed or initial state, elapsed time and input events. Capture both screenshots and numeric checkpoints. In BIT, starting with four particles made it possible to compare each projected center with the browser. Firing a shot into the formation exercised motion and decay that a matching still image could conceal. For an animated asset, comparable checkpoints might be a named joint transform at a given time and the screen position of an attached object.

**Carry forward** the replay, expected values, image tolerances and a list of deliberate differences. Keep an unchanged browser build available until the native replay passes. The [original BIT scene](../../play/bit/src/main.ts) and [source audit](../../play/bit/engine/AUDIT.md) show the scope of the example.

## 2. Establish the native renderer before porting the world

Start with a window, a camera and one visible object. Pin compatible Bevy and wgpu dependencies, commit the Cargo lockfile, enable the platform window features, and configure Bevy’s render plugin to use Vulkan. BIT used Bevy 0.14 and wgpu 0.20. Treat these as a known pairing for the example. When choosing another release, check render graph APIs, shader bindings and feature flags against that release.

Capture the **selected adapter name and backend from the running application**. Requesting Vulkan selects an API and a machine can expose multiple Vulkan adapters. On the target machine, verify that the renderer actually reports NVIDIA and Vulkan. Exercise resize, input, close and relaunch before adding custom shaders. Preserve a release launcher that resolves its own working directory and uses the lockfile, as in the [BIT launcher](../../play/bit/engine/start.sh).

## 3. Port according to what owns the data

| Browser component | Native implementation to start with | Check on the same replay |
| --- | --- | --- |
| Scene graph, groups and reusable models | Use Bevy scenes, parent–child transforms and asset handles. For authored scenes, export glTF/GLB plus a manifest for app-specific IDs and behavior. Recreate procedural geometry from its inputs. | Object counts, parent and world transforms, scale, pivots, animation clips and missing-asset handling |
| Perspective camera, pointer lock and DOM controls | Use a Bevy camera, cursor capture, input systems and UI. Keep camera look, movement and UI focus rules explicit. | Field of view, aspect after resize, mouse sensitivity, movement over time, slider commit and reset |
| Animation loop and mutable JavaScript objects | Put shared settings in resources, independently addressed objects in components, and order dependent systems explicitly. Choose the simulation clock separately from presentation. | Matching checkpoints at different render rates, including a deliberately slow frame |
| Meshes, textures and standard materials | Start with shared meshes and Bevy materials. Match color decoding, lighting, tone mapping, alpha mode, culling and depth before tuning shader arithmetic. | Fixed-exposure captures of lit, shadowed, transparent and overlapping surfaces |
| ShaderMaterial, render targets and composer passes | Port shader math to WGSL, define buffer layouts and texture bindings, then place dependent passes in the render graph. | UV orientation, clip/depth conventions, resize behavior and intermediate pass outputs |
| Instanced geometry or frequent typed-array updates | Measure update, upload and draw costs independently. Start with instancing when instances share geometry. Consider GPU-resident state when per-instance updates dominate. | Instance placement, visible count, CPU update time, upload volume and GPU time |

BIT’s sphere formation was procedural. An asset-heavy scene needs its own import and reload checks. glTF transfers authored data. Browser callbacks, custom materials and post effects still need explicit native implementations.

## 4. Preserve behavior, then move the measured bottleneck

Get one small scene working end to end. Match camera and input first so camera drift cannot masquerade as a physics or rendering error. Compare initial placement, movement, interaction, reset and UI against the replay. Measure a locked release build with the intended workload. A slow frame with low GPU utilization is a reason to inspect CPU simulation, draw submission and synchronization before reducing visual quality.

In BIT the expensive subsystem had many similar elements, local interactions and very little input from the CPU. That made the following sequence practical:

1. Keep the camera, HUD, settings and projectile events in Bevy. Extract the small set of values the GPU needs into the render world each frame.
2. Initialize particle state on the GPU. Give each particle 32 bytes and alternate two storage buffers so every invocation reads the same previous step. Advance in fixed 1/120-second steps with a four-step catch-up cap. Track achieved simulation rate because the cap can discard elapsed time.
3. Bin particles into spatial cells and check local neighbors. BIT retains eight representatives per bucket and accepts up to 32 neighbors per particle per step. This bounds dense-cell work and changes collision accuracy. Preserve a small reference case if the next application requires exact contacts.
4. Compute visibility and projected size on the GPU. Write visible indices and indirect counts, then draw points, discs or sphere impostors according to screen size. Keep offscreen simulation independent of draw visibility.
5. Run compute and draws through Bevy’s render graph using its device and scene targets. BIT draws after opaque geometry and before transmission, using scene depth. Choose the insertion point again for transparent effects, volume compositing or UI. Keep per-frame state on the device and reserve readback for diagnostics.

For a scene dominated by static meshes, the corresponding experiment might be shared geometry and fewer draw submissions. For a scene dominated by a fullscreen effect, vary render-target resolution with a fixed camera and inspect pass time and image quality. The transferable technique is to move or reduce the work that measurements identify while retaining the same replay.

## 5. Verify behavior, throughput and deployment separately

Use a low-count interactive case for inspection, a representative moving workload for timing, and a stress case for the suspected limit. In BIT the normal launcher starts at four particles. The benchmark explicitly enables moving particles. Record resolution as rendered, presentation mode, driver, GPU, revision, quality settings and competing GPU processes. On a workstation shared with an LLM, measure graphics alone and graphics during representative inference. Starting with four reduces active work while the engine still reserves buffers for its configured capacity.

From the BIT engine directory, the example can be exercised with these commands:

```sh
cargo fmt --all -- --check
cargo test --locked
./start.sh
SPIRAL_PARTICLE_BENCHMARK=200000 SPIRAL_PARTICLE_BENCHMARK_SECONDS=30 ./start.sh
SPIRAL_PARTICLE_BENCHMARK=200000 SPIRAL_PARTICLE_BENCHMARK_SECONDS=30 SPIRAL_PARTICLE_GPU_TIMINGS=1 ./start.sh
```

The recorded 200,000-particle run reached **0.41 ms p95 application frame time** and **120 simulation steps/s**. At one million, p95 was **5.50 ms** without GPU timestamps and **16.66 ms** with timestamps. Use uninstrumented runs to evaluate pacing and instrumented runs to locate cost. These were 30-second application-throughput measurements. Delivered display FPS, exact browser collision parity, concurrent inference performance and the pack’s sustained deployment gates need separate evidence.

For a new production port, follow the pack’s repeatability protocol: warm up for at least 30 seconds and until assets and pipelines are ready, take three 60-second samples, then run a ten-minute stability check. Record p50/p95/p99 frame intervals, achieved simulation rate where applicable, VRAM and any stalls or device errors. Package the release binary with its runtime assets, launch it from a clean deployment directory on each intended target, and rerun the replay. A desktop RTX result covers only that target.

## What to save for the next port

Keep a versioned record with the browser and native revisions and launch commands, asset manifest, camera/input replay, matched captures, agreed deviations, selected adapter log, benchmark workload and raw timings. For each optimization, record the symptom, measured cause, change, before/after result and fidelity trade-off. This gives the next project a way to reproduce a decision and determine whether its workload warrants the same change.

# GPU particle engine architecture and scalability

Architecture record for the Bevy/Rust particle engine in the Three.js FPS port. Measurements were made on December 12, 2026, using an NVIDIA GeForce RTX 5090, driver 595.112.07, and Vulkan.

## Why it was built

The original native implementation moved particles and resolved neighbors on the CPU. At 200,000 active particles, a controlled release benchmark measured about **278 ms per collision step**. Reusing mesh data reduced CPU mesh-update costs, but the collision pass still dominated. The GPU implementation moves particle generation, simulation, and draw preparation onto the same Vulkan device that Bevy uses to render. The Three.js reference informed the initial formation and interaction model. Cloud-like motion and volumetric rendering are future extensions explored below.

The Count slider starts at **four** to accommodate shared GPU use with local AI services. It scales logarithmically to **one million**, and the engine respawns the cloud when the count selection is committed. The desktop app launches directly, independently of the SPIRAL agent run.

## How a frame works

```text
Bevy input, HUD, and camera
        |
        v
Settings + projectile segments extracted into Bevy's render world
        |
        v
GPU spawn or reset when requested
        |
        v
Build grid -> build neighborhood mask / optional field -> integrate -> swap state
        |
        v
Frustum cull and classify by projected size
        |
        v
GPU-generated indirect draws -> Bevy color and depth targets
```

1. **Application and rendering integration.** Rust handles controls, the scene, and projectile entities. Bevy extracts the camera, count, tuning, reset revision, and projectile segments into its render world. A custom render-graph node runs after the main opaque pass and before the transmissive pass, sharing Bevy's Vulkan device and scene attachments. The CPU never walks the particle array during normal play. GPU state stays resident across frames.
2. **Particle state.** A WGSL particle has two 16-byte vectors. The first holds XYZ position and remaining life. The second holds XYZ velocity and a separation flag. Render radius derives from the global size control and particle life. The buffer index identifies the particle. The solver reads one state buffer, writes the other, and swaps the active buffer at each step. GPU initialization distributes particles across a sphere using the golden angle. The normal scene starts at rest, and the benchmark gives each particle a tangential starting velocity.
3. **Simulation clock and interactions.** The solver uses a fixed 1/120-second step. A frame can dispatch up to four steps, with elapsed time beyond that catch-up budget discarded. The benchmark reports the achieved step rate so slow simulation is visible alongside frame rate. Player proximity and projectile segments can activate simulation. A projectile imparts lateral motion and starts decay on affected particles, producing a local opening through the formation.
4. **Spatial grid.** Cell width is twice the configured particle radius. A direct-address 64³ grid covers the formation, with a separate hashed region for cells outside it. A compute pass clears occupancy and bins live particles. Counts can exceed the eight stored representatives per bucket. The solver considers the current cell and its neighbors, using cached occupied-neighbor masks at higher counts and distance checks before applying forces. It accepts at most 32 neighbors per particle per step. This bounds the cost of dense cells and approximates their interactions. The fallback checks candidate cell coordinates to filter hash collisions.
5. **Density field.** The optional Field slider uses occupancy counts to construct a force vector for each cell in the 64³ region. A finite difference of log-scaled density yields a gradient. Particles sample a force down that gradient and tend to move away from denser areas. The field currently describes a density-driven force. It carries no persistent velocity, humidity, or temperature.
6. **Rendering.** A GPU pass culls the cloud and measures projected particle diameter. It writes visible-index lists and indirect draw counts. Particles at or below 1 pixel use points, those above 1 and through 6 pixels use shaded discs, and larger ones use analytical sphere impostors. The sphere fragment shader intersects a view ray with a sphere and writes the resulting surface depth. Culling affects the draw lists independently of the physics step. The three indirect draws share the same GPU particle state.

### Source map

| Component | Source |
| --- | --- |
| Bevy scene, window, camera, and controls | [main.rs](../../play/bit/engine/src/main.rs) |
| Count and Field controls, reset, and HUD | [hud.rs](../../play/bit/engine/src/hud.rs) |
| Particle tuning and CPU-side projectile segments | [particles.rs](../../play/bit/engine/src/particles.rs) |
| GPU resources, render graph, dispatches, and benchmark | [gpu_particles.rs](../../play/bit/engine/src/gpu_particles.rs) |
| Initialization, grid, field, and local interaction solver | [particle_sim.wgsl](../../play/bit/engine/src/shaders/particle_sim.wgsl) |
| Visibility, level of detail, and indirect draw counts | [particle_cull.wgsl](../../play/bit/engine/src/shaders/particle_cull.wgsl) |
| Point, disc, and sphere shading | [particle_draw.wgsl](../../play/bit/engine/src/shaders/particle_draw.wgsl) |

## Verified performance and behavior

These are 30-second release measurements after a three-second warmup. The benchmark requested 2560×1440. The compositor sized the observed one-million-particle desktop window to 2560×1371. **Application FPS** counts frames produced by the app in uncapped mode and is distinct from display refresh. The benchmark used the default particle size, moving particles, the collision solver, and a Field value of zero.

| Particles | GPU timestamps | Application FPS | p95 application frame time | Simulation steps/s |
| ---: | --- | ---: | ---: | ---: |
| 200,000 | Off | 2,830.9 | 0.41 ms | 120.0 |
| 1,000,000 | Off | 909.5 | 5.50 ms | 120.0 |
| 200,000 | On | 2,456.5 | 0.56 ms | 120.0 |
| 1,000,000 | On | 327.9 | 16.66 ms | 119.9 |

The uninstrumented one-million run met the **8.33 ms p95** budget for 120 FPS. The instrumented run exceeded that budget. At one million, recent first-step GPU averages with profiling were 0.036 ms for grid construction, 0.011 ms for the neighborhood mask, 5.148 ms for the solver, 0.018 ms for culling, and 0.395 ms for drawing. Treat those as individual pass measurements from that run, since a frame can dispatch zero to four simulation steps.

Interactive checks verified the four-particle starting formation, that a shot opened a gap in the million-particle cloud, that the Field control moved particles, and that the window resized and closed. Three Rust parameter tests passed. Exact collision parity with the browser version, sustained worst-case close-up rendering, and performance while Strata inference is active remain unverified.

From the engine directory:

```sh
./start.sh
SPIRAL_PARTICLE_BENCHMARK=1000000 SPIRAL_PARTICLE_BENCHMARK_SECONDS=30 ./start.sh
SPIRAL_PARTICLE_BENCHMARK=1000000 SPIRAL_PARTICLE_GPU_TIMINGS=1 ./start.sh
```

The original runtime notes and measurements are in [GPU_PARTICLES.md](../../play/bit/engine/GPU_PARTICLES.md).

## Scaling strategy

The primary state alone uses **64 bytes per particle across both buffers**. At the current one-million allocation, that is 64 MB in decimal units. Grid counts, eight indices per bucket, the field and neighborhood mask, and three visible-index lists add roughly 35 MB. Bevy targets, shaders and pipelines, driver allocations, and other applications contribute to the total GPU footprint. The state and visibility buffers are preallocated for the supported maximum, even when the slider starts at four.

| Capacity | Two particle-state buffers | Status |
| ---: | ---: | --- |
| 200,000 | 12.8 MB | Measured |
| 1 million | 64 MB | Current limit and measured milestone |
| 2 million | 128 MB | Candidate for testing |
| 5 million | 320 MB | Experimental target from the design |
| 10 million | 640 MB | Experimental target from the design |

The figures above cover state storage at the listed capacity and exclude auxiliary buffers. Raising the count limit also increases the visible lists. GPU storage binding limits, dispatch and buffer sizes, available memory, and the chosen interaction model must be checked before raising it. Memory alone gives no estimate of interactive throughput.

- **Scale local physics with density.** The eight-entry bucket capacity bounds sampling, but a dense cloud still makes many candidate checks and creates contention on occupancy counters. Track occupancy histograms, overflow, accepted neighbors, and time spent solving. Compare against an exact small CPU reference before changing the solver. For denser workloads, compare compact cell lists and coherent sorting with a hybrid that uses local contacts near the player and a field for bulk motion.
- **Measure screen cost separately.** Equal counts can occupy very different numbers of pixels. Benchmark the same scene with distant, typical, and close-up camera paths. At large projected sizes, overdraw and sphere depth become more important. GPU culling and representation changes should leave offscreen simulation intact.
- **Keep hardware comparisons repeatable.** Record the revision, GPU and driver, requested and observed window sizes, particle radius and count, starting distribution, Field setting, camera path, presentation mode, warmup and sample times, and competing GPU workloads. Report p50, p95, p99, actual simulation steps per second, and VRAM. Use timestamp runs to attribute cost and uninstrumented runs to assess application frame pacing. Maintain the same count, resolution, and physics accuracy across comparisons.
- **Keep shared-GPU use practical.** Test a low-count session with inference running and a dedicated performance session. Track reserved graphics memory and shader time alongside inference demand. If larger capacities become necessary, benchmark growth-on-demand buffers and split the hot position data from velocity and lifetime data to reduce traffic in passes that only draw positions.

## How particles could become a cloud

A particle can carry density and momentum as well as the state it already has. Treat each particle as a sample with a smooth influence, then sum the influences to obtain a volume density field:

```text
density(x) = sum over i of [weight_i * kernel(distance(x, position_i))]
```

The kernel determines how far a sample contributes. Nearby samples overlap into a continuous volume. A denser region becomes more opaque, and an isolated sample becomes a faint wisp. A renderer can integrate this density along each camera ray, with transmittance decreasing roughly as `exp(-extinction * integrated_density)`. Depth-aware compositing then combines the volume with the existing scene.

For **appearance**, a lower-cost first experiment would draw soft contributions into a half-resolution buffer, filter them, and composite the result using scene depth. The current point and sphere renderer remains useful for examining individual particles during development.

For **motion**, deposit both density and momentum into grid cells. The resulting shared velocity field can advect particles and carry disturbances across the cloud. Add controlled diffusion or dissipation to let wisps spread and fade. A denser model can add pressure, buoyancy, or vortical motion when the desired effect calls for it. The existing Field control is the foundation for data exchange between particles and a grid. It currently computes a force from density, and the next experiment would give the grid velocity that persists between steps.

A repeatable acceptance check is to send a projectile through a stationary cloud and capture matched frames. Observe the gap opening, the rim curling or drifting, and the density thinning as particles spread. Record GPU time for deposition, field update, advection, volume rendering, and compositing. Compare the new effect with the existing particle renderer under the same starting conditions.

Created and installed **[Three.js to Bevy World Migration](https://chatgpt.com/skills?skill_id=6b1d2c4d4e4481919567ea372a58c563)**.

The fundamental principle is to **preserve the experience of the original world while redesigning its underlying architecture for native GPU execution.**

The skill is independent of the world's geometry type.

## 1. Universal migration pipeline

```mermaid
flowchart TD
    A["Three.js / WebGL World"] --> B["Source Analysis"]
    B --> C["World Manifest"]
    C --> D["Architecture Selection"]

    D --> E["Polygon Meshes"]
    D --> F["Voxel Worlds"]
    D --> G["Procedural Geometry"]
    D --> H["GPU Simulations"]
    D --> I["Shaders and Effects"]

    E --> J["Native Bevy World"]
    F --> J
    G --> J
    H --> J
    I --> J

    J --> K["NVIDIA Vulkan Optimization"]
    K --> L["Visual and Behavioral Verification"]
    L --> M{"Performance Target Met?"}
    M -->|No| K
    M -->|Yes| N["Standalone Rust Binary"]
```

## 2. Intelligent architecture selection

The agent determines the most appropriate native representation for each subsystem.

| Three.js source | Native Bevy strategy |
|---|---|
| Polygon environments | GLB/glTF and shared meshes |
| Thousands of identical objects | GPU instancing |
| Editable voxel worlds | Chunking and greedy meshing |
| Procedural terrain | Generated geometry and adaptive LOD |
| Particle systems | GPU compute shaders |
| Volumetric clouds | Ray marching |
| Animated characters | Skeletal animation |
| Custom GLSL shaders | WGSL |
| Physics simulations | CPU or GPU based on workload |
| Post-processing | Native render passes |
| HTML controls | Bevy UI and input systems |

A single world can use all of these simultaneously.

## 3. The most important addition — a world manifest

I would make the intermediate world manifest central to SPIRAL's migration architecture.

```json
{
  "world": "forest",
  "subsystems": [
    {
      "id": "terrain",
      "strategy": "editable_chunks"
    },
    {
      "id": "trees",
      "strategy": "gpu_instancing",
      "count": 4000
    },
    {
      "id": "buildings",
      "strategy": "shared_meshes"
    },
    {
      "id": "atmosphere",
      "strategy": "volumetric_shader"
    }
  ]
}
```

This allows agents to migrate individual subsystems independently, cache converted assets and rebuild only the components that have changed.

## 4. SPIRAL agent responsibilities

| Agent | Responsibility |
|---|---|
| **Orchestrator** | Analyze the world and select architectures |
| **Builder** | Implement Rust, Bevy and WGSL |
| **Tester** | Independently verify visual and behavioral parity |
| **Performance optimizer** | Identify and eliminate measured bottlenecks |
| **Knowledge system** | Preserve verified optimization discoveries |

These are functional roles. Your existing agents can perform multiple roles.

## 5. What the installed skill includes

- **Source snapshot utility** — captures Three.js scene hierarchy, transforms, materials, geometry counts and camera settings.
- **Architecture selection guide** — determines the appropriate conversion strategy.
- **Numeric comparison utility** — automatically identifies differences between browser and native checkpoints.
- **GPU optimization workflow** — prioritizes measured bottlenecks.
- **Performance verification protocol** — separates application throughput, GPU execution and delivered FPS.
- **SPIRAL integration guidance** — supports your existing staged acceptance and agent handoff process.

I validated the skill and tested both utilities with synthetic fixtures. A complete world migration and RTX 5090 benchmark remain to be performed.

## 6. How to invoke it

```text
Use $port-threejs-to-bevy

Analyze the existing Three.js world and migrate it
into a standalone native Rust Bevy application.

Target:
- NVIDIA RTX 5090
- Vulkan
- Ubuntu 24.04
- 2560x1440
- 120 FPS minimum

Select the optimal native architecture independently
for each subsystem.

Preserve visual appearance, interaction, physics,
camera behavior and environmental effects.

Profile, optimize, verify and retain successful
optimization discoveries for future migrations.
```

**My long-term recommendation:** Keep Three.js as your rapid visual prototyping environment and use SPIRAL as the automated migration and optimization pipeline into native Bevy worlds.

That gives you the creative development speed of JavaScript combined with the opportunity to exploit native Rust and NVIDIA GPU performance.

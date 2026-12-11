# Roadmap and phase acceptance criteria

The project is built one milestone at a time. A phase is complete only when it
compiles, is tested, is documented, and does not fake the missing parts.

## Phase 1 — Foundation (complete)

Deliverables:

- [x] Rust project with Cargo, `.gitignore`, and zero unnecessary dependencies.
- [x] Deterministic simulation loop with a fixed timestep.
- [x] LIF neuron model with configurable parameters.
- [x] Excitatory/inhibitory synapse model with weights and delays.
- [x] SoA network, packed synapses, and CSR connectivity.
- [x] 100-neuron test network with sensory drive and recurrent E/I circuitry.
- [x] Pair-based STDP with soft bounds.
- [x] Unit and integration tests (34).
- [x] Terminal inspection: raster, group rates, input-response table, sparkline.
- [x] Benchmark binary.
- [x] README, architecture notes, benchmark log, roadmap.

Acceptance evidence:

- `cargo test` passes.
- `cargo clippy --all-targets` is clean.
- `cargo run --release` produces a deterministic raster and stable activity.
- 10k/500k benchmark completes and reports timing/memory.
- No desktop, body, or behavioural code is present yet.

## Phase 2 — Neural engine (complete)

Deliverables:

- [x] Reusable three-group circuit (`sensory`, local excitatory, feedback
      inhibitory) shared by the demo, tests, and stability sweep.
- [x] Group proportions preserved at 100 / 1,000 / 10,000 neurons; connection
      probabilities scaled by `100 / N` so expected in-degree stays comparable.
- [x] Dedicated multi-scale demo, not only a benchmark target.
- [x] Group-level inspection: per-group rates, active neurons, mean voltage,
      mean outgoing weight, E/I counts, connectivity matrix, weight summary, and
      binned activity traces.
- [x] Multi-seed stability sweep (10 seeds × 60 s at 1,000 neurons).
- [x] 10,000-neuron multi-minute validation (3 seeds × 180 s).
- [x] Plasticity-off control run.
- [x] Homeostatic scaling decision based on measurements: not required yet;
      re-measure over hours in phase 4/8.
- [x] Tuning assumptions and results documented in
      [ARCHITECTURE.md](ARCHITECTURE.md) and [BENCHMARKS.md](BENCHMARKS.md).

Acceptance evidence:

- `cargo test` passes (45 tests).
- `cargo clippy --all-targets` is clean.
- 1,000 neurons: 10/10 seeds stable at 60 s; 5/5 stable at 300 s.
- 10,000 neurons: 3/3 seeds stable at 60 s and 3/3 at 180 s.
- Plasticity-off control: 3/3 stable with zero weight drift.
- Same code path scales from 100 to 10,000 neurons without special cases.
- No scripted behaviour; only network dynamics and inputs.
- Performance measured before any Rayon work.

Known phase-2 limitations:

- The stimulus response of local recurrent activity is weaker at 1,000–10,000
  neurons than at 100 (about 1.2× versus 1.7×), because tonic recurrent drive
  dominates. This is documented, not hidden; it is tuning input for phase 3.
- Mean weight drift is small but grows with time. Homeostasis remains a
  measured follow-up, not a solved problem.
- No body, senses, reward, or behaviour exists yet.

## Phase 3 — Organism

- Fly body state in 2D (position, heading, altitude/state, velocity).
- Motor groups whose filtered activity maps to walking, flying, turning,
  acceleration, landing, take-off, feeding, and resting.
- Physical movement integrated from motor output, not animation scripts.
- Vision, smell, and touch encoded as receptor currents or receptor neurons.
- Sprite animation driven by body state (idle, walk, fly, feed, rest).
- Tests for body physics and sensor encoding.

Acceptance criteria:

- The fly moves only because motor neurons are active.
- Changing sensory input changes behaviour through the network.
- No `if food_nearby { walk_to_food() }` shortcuts.

## Phase 4 — Survival

- Hunger rises over time and falls with feeding.
- Energy drains with activity and recovers with rest.
- Sleep/rest states and recovery.
- Metabolism processes food.
- Internal state modulates sensory gain, background drive, or neuromodulation,
  providing input to the brain rather than overriding it.
- Tests for need dynamics and feeding.

## Phase 5 — Learning and memory

- Reward signal from food/rest that modulates plasticity.
- Spatial memory and food-location memory.
- Associative learning (for example odour → food).
- Behavioural adaptation measured across trials.
- Memory persists across sleep.
- Tests demonstrating learning beyond random drift.

## Phase 6 — Environment

- Navigable 2D world.
- Food sources and depletion/regrowth.
- Obstacles, surfaces, light sources, boundaries.
- Sensory encoders for vision, smell, touch.
- World state saved with the organism.

## Phase 7 — Windows desktop integration

- Transparent, borderless, always-on-desktop window.
- Click-through mode.
- Pause, hide, and optional start with Windows.
- Reliable z-order/window-layer behaviour without destabilising the desktop.
- Optional egui developer dashboard with brain, organism, and performance views.
- Versioned, atomic, corruption-resistant saves.
- Keep platform code isolated from the neural engine.

## Phase 8 — Optimization and stabilization

- Profile the full application, not only the network.
- Optimize the measured hot paths.
- Long-running stability tests (hours, multiple seeds).
- Memory and CPU budgets verified against the 1 GB target.
- Rendering FPS and simulation frequency instrumentation.
- Fix leaks, drift, and edge cases.

## Non-negotiable rules

- Every milestone compiles and is tested.
- Mark missing features as TODO; never present them as working.
- No LLM or external service fakes intelligence.
- Benchmark before parallelising or adding GPU complexity.
- Keep neural computation independent from rendering and Windows-specific code.
- Keep dependencies minimal and justified.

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

## Phase 2 — Neural engine (next)

Some phase-2 capabilities already exist because phase 1 needed them. Remaining
work should not be declared complete without a dedicated validation run.

Already available:

- neuron groups with per-group parameters and transmitter types,
- excitatory and inhibitory connections,
- STDP and learning counters,
- 10k/500k benchmark,
- CSR inspection APIs.

Remaining:

- [ ] Dedicated 1,000-neuron behavioural demo (not only a benchmark target).
- [ ] Group-level inspection: per-group rates over time, E/I balance, weight
      distributions, and a compact connectivity summary.
- [ ] Multi-seed stability sweep (at least 10 seeds, 60 s simulated each).
- [ ] Confirm the 10k network remains stable for several simulated minutes with
      different seeds and drive levels.
- [ ] Decide whether homeostatic scaling is needed before phase 3, based on
      measurements rather than guesswork.
- [ ] Document tuning assumptions and any parameter changes.

Acceptance criteria:

- 1,000 neurons run deterministically and remain active without seizures or
  silence.
- The same code path scales to 10,000 neurons without special cases.
- No scripted behaviour; only network dynamics and inputs.
- Performance measured before any Rayon work.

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

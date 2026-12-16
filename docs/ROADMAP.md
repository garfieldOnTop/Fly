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

## Phase 3 — Organism (complete)

Deliverables:

- [x] 2D body state (position, heading, forward speed, turn rate) with drag and
      speed/turn limits.
- [x] Nine-group organism circuit: left/right vision, odour, touch, local,
      inhibitory, and forward/left/right motor pools.
- [x] Physical movement integrated from filtered motor-neuron spikes, not
      animation scripts.
- [x] Vision, odour, and touch encoded as receptor currents from a placeholder
      scene.
- [x] Lateralised visual wiring so a light on one side biases a turn toward it
      through the network.
- [x] Closed-loop `fly-organism` demo with body trace, group activity, sensor and
      motor means, connectivity, and an ASCII path plot.
- [x] Live terminal dashboard with real-time throttle, showing pose, sensors,
      motor rates, spike rate, and a growing path map; `--no-live` keeps plain
      output for pipes and plain consoles.
- [x] Tests for body physics, sensor encoding, motor filtering and decoding,
      organism construction, determinism, motor-driven motion, and closed-loop
      light steering.
- [x] 100 / 1,000 / 10,000-neuron organism runs and a 300 s stability run.
- [x] Documentation of scope, equations, tuning, and the deferred features.

Acceptance evidence:

- `cargo test` passes (68 tests: 53 unit + 2 binary + 13 integration).
- `cargo clippy --all-targets -- -D warnings` is clean.
- The fly moves only because motor neurons are active.
- Changing the scene (left vs right light) changes the turn direction through
  the network; the closed-loop steering test pins this.
- The 20 s walk works with STDP disabled, so it is not hidden learning.
- 100 / 1,000 / 10,000 neurons all reach the light neighbourhood; 1,000 neurons
  run at about 40–46× real time and stay stable for 300 s.
- No `if light_nearby { turn_to_light() }` shortcut exists.

Known phase-3 limitations:

- Ground locomotion only; flying, altitude, take-off, and landing are TODO.
- The scene is a placeholder: no world, distributed food, obstacle, or
  collision. Phase 4 adds one contact food patch.
- Vision is two intensity channels, not an image; odour is one concentration;
  touch is a proximity surface.
- The lateralised visual pathway is hand-wired, not learned.
- The body is a point mass with drag, not articulated biomechanics.
- No hunger, energy, or rest in phase 3; these are added in phase 4.
- The motor pools are fixed at three; flight/feeding/rest pools come later.
- Sprite animation is phase 7.

## Phase 4 — Survival (complete)

Deliverables:

- [x] Hunger rises over time and with activity, and falls with feeding.
- [x] Energy drains with activity and recovers during rest.
- [x] Rest/sleep state with hysteresis and recovery.
- [x] Metabolism converts gut contents into energy over time.
- [x] Internal state modulates receptor gain and background drive, providing
      input to the brain rather than overriding motor commands.
- [x] A placeholder food patch that depletes on contact.
- [x] Tests for need dynamics, rest hysteresis, digestion, feeding, and
      modulation.
- [x] Live and final reporting for hunger, energy, gut, rest, food, and gains.
- [x] Documentation of scope, equations, tuning, and deferred features.

Acceptance evidence:

- `cargo test` passes (80 tests: 65 unit + 2 binary + 13 integration).
- `cargo clippy --all-targets -- -D warnings` is clean.
- Hunger and energy respond to activity and rest, and feeding lowers hunger.
- Food is consumed only inside the patch radius and is processed through the gut.
- Survival state changes receptor gain and background drive; a test pins that it
  does not write `last_rates` or `last_drive`.
- 60 s with `--food-at-light` eats about 10.35 of 12 units and reaches hunger 0.
- 180 s with `--no-food` enters rest for about 24 s and ends awake at energy 0.58.
- The phase-3 closed-loop steering still works with survival active.

Known phase-4 limitations:

- One placeholder patch, no distributed or regrowing food.
- One nutrient type; no water, toxins, or food quality.
- Rest is a binary homeostatic state, not sleep staging or circadian rhythm.
- Hunger and energy are scalar and identical across individuals.
- No feeding motor pool, mouth biomechanics, or learned food-seeking.
- Reward learning and food memory are phase 5; persistence is phase 7.

## Phase 5 — Learning and memory (complete)

Deliverables:

- [x] Reward signal from food and rest that raises a decaying scalar trace.
- [x] Reward-modulated STDP: the trace scales excitatory potentiation and
      depression; inhibitory updates stay unmodulated.
- [x] Spatial/food-location memory that stores one position and a scalar
      strength.
- [x] Associative learning demonstrated by pairing an odour pulse with a
      forward-motor burst; reward strengthens the odour → forward pathway.
- [x] Behavioural adaptation measured across trials by the conditioning demo,
      alongside the direct pathway weight.
- [x] Memory decays while awake and is preserved/consolidated during rest; sleep
      does not fabricate a memory when strength is zero.
- [x] Memory recall biases visual receptor input and, through the existing
      visual pathway, turning; it never writes a motor command.
- [x] `--no-reward` and `--no-memory` switches on the organism demo, plus
      reward/memory reporting in the final and live output.
- [x] Tests for rewarded LTP, unscaled inhibitory updates, reward-trace
      clamping/decay, invalid parameters, feeding reward, rest reward, memory
      encoding/decay/consolidation/recall, memory-biased turning, and
      reward-strengthened odour → forward weights.
- [x] Documentation of equations, defaults, flags, measured runs, and limits.

Acceptance evidence:

- `cargo test` passes (95 tests: 76 unit + 2 binary + 17 integration).
- `cargo clippy --all-targets -- -D warnings` is clean.
- With reward, excitatory LTP is more than double the unrewarded control in the
  two-neuron test; inhibitory updates are bit-identical with and without reward.
- Feeding raises the reward trace and records the food position; resting raises
  the reward trace.
- A remembered food position biases the corresponding eye and produces a turn in
  that direction through the network.
- In the conditioning demo, the rewarded run ends with a stronger odour → forward
  weight than the control (13.159 vs 11.768 mV over 40 synapses at 1,000
  neurons, 8 trials).
- 60 s `--food-at-light` eats 12.03 units and leaves memory at `(250, 180)` with
  strength 0.93; 180 s `--no-food` leaves no phantom memory after the
  sleep-consolidation fix.
- `--no-reward` still forms a memory, and `--no-memory` still rewards feeding, so
  the two systems can be isolated.

Known phase-5 limitations:

- One global reward scalar; no pathway-specific credit assignment, value
  function, or policy.
- Reward comes from food and rest only.
- Spatial memory holds one position and one strength; no map, multiple sites,
  odour identity, route, or episode replay.
- Recall is a visual current, not a motor command.
- Sleep consolidation is a scalar rule, not sleep staging, replay, or circadian
  control.
- The conditioning probe is noisy because the direct pathway is sparse; the
  pathway-weight comparison is the stronger evidence.
- Reward, memory, and their traces are not persisted yet; persistence is
  phase 7.

## Phase 6 — Environment (complete)

Deliverables:

- [x] Navigable bounded 2D world with rectangular limits and collision margins.
- [x] Point light sources with distance attenuation and solid-obstacle occlusion.
- [x] Distributed food sources that deplete on contact and regrow toward capacity.
- [x] Food also acts as the odour source, with exponential attenuation and partial
      leakage through walls.
- [x] Circular and rectangular solid obstacles that block movement, light, and
      most odour, plus non-solid tactile surface segments.
- [x] Vision, odour, and touch sampled from the world instead of the phase-3
      placeholder scene.
- [x] Collision resolution that pushes the body out of solids, damps speed and
      turn rate, and never changes heading or writes a motor command.
- [x] Multi-source feeding through `World::feed_at`, with the gut cap still
      enforced by `SurvivalState::feed`.
- [x] World state owned by the organism and carried in a `WorldSnapshot` of time
      and per-source food amounts.
- [x] `fly-organism` world setup/reporting, a world-aware ASCII map (`L`, `F`,
      `#`, `=`), and a collision indicator.
- [x] Flags: `--food <UNITS>` distributes total initial food by capacity,
      `--food-at-light` clusters sources around the first light, and `--no-food`
      removes every source so regrowth cannot reintroduce food.
- [x] Tests for sampling, attenuation, occlusion, odour leakage, touch,
      collision, feeding, regrowth, snapshots, invalid configuration, and
      organism-level world use.
- [x] Documentation of equations, defaults, flags, measured runs, and limits.

Acceptance evidence:

- `cargo test` passes (108 tests: 89 unit + 2 binary + 17 integration).
- `cargo clippy --all-targets -- -D warnings` is clean.
- A left/right light still produces the corresponding eye bias; a solid obstacle
  between the fly and a light drives both visual channels to zero.
- Odour tracks remaining food, sums multiple sources, and falls when a wall
  blocks the straight path.
- Touch rises near boundaries, obstacles, and surfaces and is zero away from
  them.
- Food is consumed only inside a source radius, respects the gut cap, depletes,
  and regrows toward capacity.
- Collision keeps the body inside bounds and out of obstacles without changing
  heading or motor rates; the test pins the position correction.
- 60 s `--food-at-light` eats 14.67 units, ends with memory `(246, 173)` at
  strength 1.00, and runs at roughly 78k–146k steps/s (20–37× real time).
- 60 s `--food-at-light --no-reward` eats 14.71 units with a zero reward trace and
  0 rewarded updates, so world feeding is isolated from reward.
- 60 s default eats nothing and leaves 14.98 of 20 capacity after regrowth.
- 180 s `--no-food` enters rest for 24.0 s, ends at energy 0.55, forms no phantom
  memory, and runs at roughly 145k–186k steps/s (36–47× real time).
- `fly-conditioning` is unchanged by the world refactor: final odour response
  103.981 vs 100.182 Hz and odour → forward weight 13.159 vs 11.768 mV.

Known phase-6 limitations:

- The world is a 2D plane with simple geometry: no fluid dynamics, odour plume,
  texture, image, or articulated collision.
- Light attenuation is `1 / (1 + d / light_scale)` with binary occlusion, not
  radiance transport or shadows with soft edges.
- Odour leaks through every solid at a fixed 10%; there is no wind, diffusion, or
  source-specific chemistry.
- Surfaces are tactile segments; they do not support landing, climbing, or
  friction.
- Collision is positional correction plus speed damping, not impulse-based
  physics.
- Food is a scalar amount per source with one nutrient and one bite rate; there is
  no food identity, handling time, or competitor.
- The world is owned in memory but not written to disk; persistence is phase 7.
- The desktop overlay, sprite, and camera are phase 7.
- Tuning values are chosen for a watchable demo, not measured from a real fly or
  environment.

## Phase 7 — Windows desktop integration (complete)

Deliverables:

- [x] Versioned, checksummed, atomic, corruption-resistant save format for the
      whole organism (configuration, network, body, world, survival, memory,
      motor filter, recent outputs, and RNG).
- [x] Backup fallback (`.bak`) so a corrupt or truncated main save cannot lose the
      last good state, plus a `.tmp`-then-rename write.
- [x] Snapshot/restore hooks for the network, spatial memory, and RNG so a load
      resumes the exact simulation.
- [x] Platform-free library: saves and snapshots live in `src/save.rs` inside the
      `#![forbid(unsafe_code)]` crate.
- [x] `fly-desktop` binary with a small transparent, borderless, per-pixel-alpha
      layered window that follows the fly.
- [x] Desktop-layer parenting (WorkerW) with a topmost, non-activating fallback;
      Explorer restart is detected and the overlay drops back to topmost.
- [x] Click-through mode, hide/show, and pause/resume through global hotkeys.
- [x] Optional start with Windows via an `HKCU\...\Run` entry, with install and
      remove commands.
- [x] Autosave on an interval, manual save, and save-on-quit.
- [x] Procedural anti-aliased fly rendering (body, wings, legs, eyes, antennae,
      shadow, pause badge); no image assets.
- [x] Headless mode, deterministic smoke test, and a rotating log file.
- [x] Tests for deterministic save/resume, preserved learned weights and memory,
      checksum corruption, unknown version, truncation, bad magic, topology
      mismatch, and backup fallback.
- [x] Documentation of the format, the desktop layer, controls, and limits.

Acceptance evidence:

- `cargo test --all-targets` passes (117 tests: 97 unit + 2 binary + 18
  integration).
- `cargo clippy --all-targets -- -D warnings` is clean.
- `fly-desktop --smoke-test` runs 500 steps and round-trips through
  `save_to_bytes`/`load_from_bytes` with identical network and RNG state.
- `fly-desktop --headless --seconds N` and a windowed `--frames N` run both start,
  simulate, and stop cleanly; save→load across two processes resumes simulated
  time and state.
- The save is `DFLY`-magic, version `1`, length-prefixed, FNV-1a checksummed; a
  flipped payload byte, unknown version, truncation, bad magic, and a removed
  synapse are all rejected with a specific error.
- A corrupt main save falls back to `.bak` and resumes the last good state.
- `--install-startup` writes the expected `HKCU\...\Run` value and
  `--remove-startup` deletes it.
- The library crate still has `#![forbid(unsafe_code)]`; only the desktop binary
  contains Win32 FFI.

Known phase-7 limitations:

- The overlay renders a small procedural sprite, not a sprite sheet or animated
  wing biomechanics.
- WorkerW parenting is an undocumented Windows trick; if Explorer does not expose
  WorkerW, the overlay falls back to a topmost window instead of failing.
- No egui developer dashboard yet; the phase-3 live terminal dashboard remains the
  inspection tool, and an egui panel is deferred to phase 8.
- Saves are whole-state snapshots, not an append-only journal or a schema
  migration framework; unknown versions are rejected rather than upgraded.
- The save checksum is FNV-1a (integrity against corruption), not a
  cryptographic signature.
- No multi-monitor DPI-aware placement beyond the primary work area.
- Rendering is single-threaded software rasterisation.

## Phase 8 — Optimization and stabilization (complete)

Deliverables:

- [x] Full-application profiler (`fly-profile`): whole-organism throughput, a
      timed replica of every public `Organism::step` stage, and save/load size
      and timing.
- [x] Long-run soak mode with invariant checks: finite body and network state,
      bounded hunger/energy/gut/memory/food, bounded reward trace, and a
      non-collapsed mean weight.
- [x] Optimization of the measured hot path (the network step): slice/zip
      integration, slice current decay and delivery, and a conditional subtract
      instead of a per-synapse modulo in spike scheduling.
- [x] A validated range-input API for population-wide external currents (tonic
      drive and receptor pools), with bounds and finiteness checked once.
- [x] Runtime instrumentation in `fly-desktop` behind `--stats`: render FPS,
      simulation steps/s, real-time factor, render and frame milliseconds,
      process working set, and network heap estimate.
- [x] Memory and CPU budgets checked against 1 GB, 60 FPS, and 4,000 steps/s.
- [x] Stability runs over hours of simulated time and multiple seeds.
- [x] README, ARCHITECTURE, BENCHMARKS, and ROADMAP updated for phase 8.

Acceptance evidence:

- Profile at 1,000 neurons (release, best of five 60 s runs): 5.99 µs/step,
  ~166,900 steps/s, 41.7× real time. Phase shares: network 77.3%, background
  drive 6.6%, world sampling 6.5%, and every other stage at or below 1.5%.
- Profile at 10,000 neurons: the network is 94.6% of the step, background drive
  3.2%, world sampling 0.7%. Whole-step throughput measured between 8.4k and
  13.5k steps/s (2.1–3.4× real time) depending on machine load; the desktop loop
  still held 60 FPS and 1.00× real time.
- Before/after network optimization (minimum of three runs each, same session,
  change stashed for the "before" column):

  | Step | Before | After | Change |
  | --- | --- | --- | --- |
  | 1k network | 4.58 µs | 2.97 µs | −35% |
  | 1k whole organism | 8.25 µs | 6.46 µs | −22% |
  | 10k network | 38.84 µs | 27.24 µs | −30% |
  | 10k whole organism | 83.93 µs | 73.98 µs | −12% |

- `fly-desktop --stats` at 1,000 neurons: 60 FPS, ~4,000 sim steps/s, 1.00× real
  time, 0.3 ms render, 0.9 ms frame, 8.7 MiB working set, 0.67 MiB network heap.
  At 10,000 neurons: 60 FPS, ~4,000 steps/s, 1.00×, 0.3 ms render, 5.3–6.4 ms
  frame, 14.6 MiB working set, 8.24 MiB network heap.
- Soak: 1k × 3 seeds × 60 s and 10k × 1 seed × 60 s pass with zero invariant
  failures; 1k × 2 seeds × 3,600 s simulated (14.4M steps each) also pass. Mean
  weight drift was +5.3–5.5% after 60 s and +13.6% / +13.9% after one simulated
  hour, inside the guarded 0.1×–10× range and not runaway.
- Working set stayed flat while a one-hour simulated soak ran; there is no
  per-step growth.
- Save/load at 1k: 535 KB, encode 1.6 ms, decode 4.0 ms, write 6.2 ms, load
  14.7 ms. At 10k: 5.36 MB, encode 14.6 ms, decode 206 ms, write 43 ms, load
  212 ms.
- `cargo test --all-targets` passes (117 tests), and
  `cargo clippy --all-targets -- -D warnings` is clean.

Known phase-8 limitations:

- Wall times vary by more than 2× with background CPU load on this machine; the
  numbers above are representative, not exact. The profiler reports the fastest
  of several timed phase passes, while whole-step throughput is authoritative.
- The phase replica does not time the rest reward, a scalar update, and its
  phases are measured in a separate pass, so the sum of phases is an optimistic
  bound rather than the measured whole-step average.
- Background drive is dominated by its random draws. Replacing per-neuron tonic
  calls with the range API did not measurably change it (about 3.8 µs at 10k);
  the API was kept for simpler, redundant-validation-free code.
- The engine remains single-threaded. The measured headroom makes Rayon and GPU
  work unnecessary, so they stay TODO rather than being added speculatively.
- The egui developer dashboard remains TODO; the phase-3 live terminal dashboard
  and the new statistics line are the inspection tools.
- Soak tests check invariants and weight bounds, not behavioural correctness or
  biological plausibility.

## Post-phase-8 refinement — food markers in the desktop overlay (complete)

- [x] Draw one marker per food source in the overlay: a small green tuft at its
      relative position when the source is within 220 world units of the fly, or
      a dot pinned to a rim about 5 px inside the edge pointing toward it when
      farther away. Screen y is flipped and the local view radius maps to the
      rim.
- [x] Marker brightness follows remaining food and distance; depleted sources
      stay visible but dim. Markers are drawn behind the fly.
- [x] Keep markers presentation-only: the overlay reads world state and never
      writes it, and the fly still finds food only through its own odour and
      touch senses.
- [x] Add projection and raster tests (9 in the desktop binary; 126 tests
      total). Rendering remains about 0.3 ms per frame and the desktop loop
      still holds ~60 FPS with 1.00× real time at 1,000 neurons.

Limitations: the overlay still follows the fly and shows only a local view plus
rim directions, not a full-screen world map. At 100 world units from the fly a
marker is about 20 px from the overlay centre, so a patch is hidden behind the
fly when the fly is almost on top of it. There is no option to turn markers off
yet.

## Non-negotiable rules

- Every milestone compiles and is tested.
- Mark missing features as TODO; never present them as working.
- No LLM or external service fakes intelligence.
- Benchmark before parallelising or adding GPU complexity.
- Keep neural computation independent from rendering and Windows-specific code.
- Keep dependencies minimal and justified.

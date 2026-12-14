# Desktop Fly

One autonomous, biologically inspired digital fruit fly that will live on the
Windows desktop.

> **Status: Phase 6 complete — environment.**
> The repository contains a working spiking neural network with a reusable
> 100 / 1,000 / 10,000-neuron circuit (phases 1–2), a physical 2D body,
> receptor encoders for vision, odour, and touch, a filtered motor readout, and
> a deterministic closed sensorimotor loop (phase 3), plus hunger, energy,
> feeding, rest, and metabolism (phase 4), reward-modulated STDP with a
> remembered food location (phase 5), and a bounded world with lights,
> distributed regrowing food, obstacles, surfaces, occlusion, and collision
> (phase 6).
> There is **no desktop overlay or persistence yet**. Those are later phases and
> are marked as TODO below.

This is a biologically *inspired* simulation, not a complete biological fly,
not a claim of insect cognition, and not proof of consciousness. The neuron and
synapse models are deliberately reduced and scientifically honest about it.
See [Scientific honesty](#scientific-honesty).

---

## What works right now

- **LIF neurons** with configurable membrane time constant, synaptic time
  constant, resting/reset/threshold voltages, refractory period, and lower
  voltage clamp.
- **Excitatory and inhibitory synapses** with adjustable weight magnitude and
  per-synapse transmission delay.
- **Sparse SoA network** — structure-of-arrays state, packed synapse storage,
  and CSR outgoing/incoming indices. No per-neuron heap allocation in the
  simulation loop.
- **Delayed spike delivery** through a pre-allocated ring buffer.
- **Pair-based STDP** with exponential traces, soft weight bounds, and
  potentiation/depression counters.
- **Reward-modulated STDP** — a decaying scalar reward trace, raised by food and
  rest, scales excitatory potentiation and depression. Inhibitory STDP stays
  unscaled so excitation/inhibition balance is preserved.
- **Deterministic simulation** from a seed, with a small built-in RNG.
- **Reusable three-group circuit** (`sensory`, local excitatory, feedback
  inhibitory) built by the library, not hard-coded in the demo. It runs at 100,
  1,000, or 10,000 neurons with fixed group proportions and an expected
  in-degree kept comparable across scales.
- **Nine-group organism circuit** (left/right vision, odour, touch, local,
  inhibitory, and forward/left/right motor pools) with the same scaling rule.
- **2D body physics** — position, heading, forward speed, turn rate, drag, and
  speed limits. The body integrates only a motor drive decoded from motor
  spikes; it never reads sensor state or a script.
- **Receptor encoders** for left/right vision, odour concentration, and touch,
  driven by a bounded 2D `World` with light sources, food/odour sources, solid
  obstacles, and tactile surfaces. These are receptor currents, not perception or
  image processing.
- **World simulation** — food sources deplete on contact and regrow toward
  capacity; point lights attenuate with distance and are occluded by solids;
  odour decays exponentially and leaks through walls at 10%; touch rises near
  bounds, obstacles, and surfaces; collision pushes the body out of solids and
  damps speed and turn rate without changing heading or motor commands.
- **Filtered motor readout** that converts per-pool spike rates into forward and
  turn commands. Vision is wired laterally so a light on one side biases a turn
  toward it through the network.
- **Closed-loop demo** (`fly-organism`) that walks the fly around the world from
  sensor input alone, with a live terminal dashboard (path, sensors, motor rates,
  hunger, energy) and a final world-aware ASCII map with per-group statistics.
- **Survival physiology** — hunger rises over time and with activity, energy
  drains with movement and recovers during rest, food is ingested on contact and
  processed through the gut, and rest has hysteresis. These states modulate
  receptor gain and background drive; they do not set motor rates or move the
  body.
- **Spatial food memory** — feeding stores one food position and a scalar
  strength. The memory decays while awake, is preserved and consolidated during
  rest, and biases left/right visual receptor currents toward the remembered
  bearing. It never writes a motor command.
- **Odour-conditioning demo** (`fly-conditioning`) that trains two organisms with
  identical wiring and pairing, rewards only one, and reports the odour-evoked
  forward response per trial plus the direct odour → forward weight.
- **Group-level inspection** — per-group firing rates, active-neuron counts,
  mean voltage, outgoing weight, a group-to-group connectivity matrix, weight
  distributions, and binned activity traces.
- **100 / 1,000 / 10,000-neuron demo** with an ASCII spike raster, input-response
  table, and per-group activity sparklines.
- **Multi-seed stability sweep** (`brain-stability`) with explicit pass/fail
  criteria for silence, hyperactivity, inactivity, and weight collapse.
- **10,000-neuron / 500,000-synapse benchmark** with timing and memory report.
- **108 automated tests** covering LIF integration, firing/reset/refractory,
  synaptic sign, delay timing, current decay, STDP order and bounds,
  reward-gated excitation, unscaled inhibition, reward-trace decay, CSR wiring,
  RNG determinism, validation errors, circuit scaling, body integration, sensor
  encoding, motor decoding, closed-loop steering, live path rendering, hunger
  and energy dynamics, resting hysteresis, digestion, feeding, survival
  modulation, memory encoding/decay/recall, sleep consolidation, reward-driven
  strengthening of an odour → forward pathway, world validation, light and odour
  attenuation, occlusion, odour leakage, touch, collision, food depletion and
  regrowth, and world snapshots.
- **Zero external crate dependencies** in phases 1–6. Dependencies will be
  added only when a phase needs them.
- **No `unsafe` code** (`#![forbid(unsafe_code)]`).

## Explicitly not implemented yet

These are TODO, not hidden or faked:

| Area | Status |
| --- | --- |
| Ground locomotion (forward speed, turning) | Implemented in phase 3 |
| Flying, altitude, take-off, landing | TODO — later phase |
| Hunger, energy, rest, feeding, metabolism | Implemented in phase 4 |
| Full sleep architecture / circadian rhythm | TODO — later phase; phase 5 consolidates memory during rest but has no sleep staging |
| Real vision and olfaction (images, diffusion, plumes) | TODO — later phase; phase 6 samples scalar light and odour fields |
| Collision detection, obstacles, surfaces | Implemented in phase 6 (positional correction, no impulse physics) |
| World, distributed food, lighting | Implemented in phase 6 (bounded 2D world, depleting/regrowing food) |
| Reward-modulated STDP, odour conditioning | Implemented in phase 5 |
| Spatial food memory and sleep consolidation | Implemented in phase 5 (one position, no map) |
| Full reinforcement learning / dopamine model | TODO — deliberately out of scope; the reward trace is a reduced scalar |
| Persisted world, memory, and survival state | TODO — phase 7; phase 6 snapshots the world in memory only |
| Transparent desktop window, click-through, startup | TODO — phase 7 |
| Persistence and versioned saves | TODO — phase 7 |
| egui developer dashboard | TODO — phase 7/8 |
| Rayon parallelism, GPU rendering, optimizations | TODO — phase 8 |
| Fly sprite assets and animation | TODO — phase 7 |

The neural engine, body, receptors, and survival layer have **no rendering or
Windows dependency**. They can be tested headlessly and embedded in the later
desktop shell.

---

## Quick start

### Prerequisites

- Rust **stable** 1.80 or newer. Install from <https://rustup.rs>.
- On Windows, either:
  - the standard MSVC toolchain (Visual Studio Build Tools), or
  - the GNU toolchain plus MinGW-w64 (`rustup default stable-x86_64-pc-windows-gnu`).

The project uses only the Rust standard library, so it builds offline once the
toolchain is installed.

### Build and run

```text
cargo run --release
```

The demo prints wiring, simulation statistics, group firing rates, a terminal
spike raster, and an activity sparkline. It is deterministic for a given seed.
Use `--neurons` to run the same code path at 100, 1,000, or 10,000 neurons.

Useful options:

```text
cargo run --release -- --duration 10 --seed 7
cargo run --release -- --neurons 1000 --duration 10 --no-raster
cargo run --release -- --neurons 10000 --duration 2 --no-raster
cargo run --release -- --duration 2 --no-plasticity
cargo run --release -- --help
```

`--no-plasticity` freezes STDP and is useful for comparing behaviour with and
without learning. `--no-raster` skips the per-neuron raster when inspecting
large circuits.

### Organism demo

```text
cargo run --release --bin fly-organism -- --duration 20
cargo run --release --bin fly-organism -- --neurons 100 --duration 20
cargo run --release --bin fly-organism -- --neurons 10000 --duration 20
```

The organism demo runs the closed sensorimotor loop: the fly samples a bounded
2D world (lights, distributed food, obstacles, surfaces), receptor neurons inject
current into the spiking network, filtered motor spikes drive forward/turn
commands, and the 2D body integrates them. The world resolves collisions and
depletes or regrows food. Hunger and energy change receptor gain and background
drive; feeding happens only on contact with a food source and raises a reward
trace, which scales excitatory STDP; a meal also stores the source position in
spatial memory, whose recall adds currents to the visual pools. It prints body
state, world setup, survival state, learning/memory state, group activity, sensor
and motor means, connectivity, and an ASCII world map. Use `--no-plasticity` to
confirm the walk does not depend on learning, `--no-reward` to isolate memory, or
`--no-memory` to isolate reward.

In an ANSI-capable terminal (Windows Terminal, VS Code, Git Bash) it opens a
live dashboard and throttles to real time so you can watch the fly move:

```text
cargo run --release --bin fly-organism -- --duration 60
cargo run --release --bin fly-organism -- --duration 60 --speed 4
cargo run --release --bin fly-organism -- --duration 60 --food-at-light
cargo run --release --bin fly-organism -- --duration 180 --no-food
cargo run --release --bin fly-organism -- --duration 20 --no-live
cargo run --release --bin fly-organism -- --duration 20 --live --speed 0
```

- `--speed 1` is real time (the default with live view); `--speed 4` runs four
  simulated seconds per wall second; `--speed 0` removes the throttle.
- `--no-live` gives plain scrolling output and is the automatic fallback when
  stdout is piped or the terminal does not look ANSI-capable.
- `--refresh-ms` changes the dashboard refresh period.
- The final report separates wall time from engine time, so a throttled live run
  still shows the network's real steps/s and real-time factor.
- The default world distributes 12 food units across three depleting, regrowing
  sources. `--food <UNITS>` changes the total and distributes it by capacity,
  `--food-at-light` clusters the sources around the first light so the fly can
  reach them, and `--no-food` removes every source. A long run without food
  drains energy and enters the rest state; feeding sates hunger and restores
  energy through digestion.
- The ASCII map marks `L` lights, `F` food, `#` solid bounds/obstacles, `=`
  non-solid surfaces, `S` start, `E` end, and `*` the path. The live line shows a
  `collision` marker on steps corrected by the world.
- `--no-reward` disables reward modulation of STDP while leaving memory intact;
  `--no-memory` disables spatial memory while leaving reward intact. The final
  report shows the reward trace, rewarded-update count, remembered position and
  strength, and the recall currents.

### Odour-conditioning demo

```text
cargo run --release --bin fly-conditioning
cargo run --release --bin fly-conditioning -- --trials 12 --train-steps 20
cargo run --release --bin fly-conditioning -- --seed 7 --neurons 1000
```

Two organisms are built from the same seed and wiring. Both get the same paired
training — an odour pulse followed by a burst of forward-motor activity — but
only the rewarded run receives a reward at the forward burst, which scales the
excitatory STDP that binds odour to forward. A probe before and after every trial
measures the forward-motor response to odour alone with plasticity disabled, and
the final report compares the direct odour → forward weight. This is a reduced
conditioning paradigm, not a claim that the fly understands food.

### Stability sweep

```text
cargo run --release --bin brain-stability -- --neurons 1000 --seeds 10 --duration 60
cargo run --release --bin brain-stability -- --neurons 10000 --seeds 3 --duration 180
cargo run --release --bin brain-stability -- --neurons 1000 --seeds 3 --duration 60 --no-plasticity
```

The sweep runs each seed from a fresh circuit and fails if any run is silent,
hyperactive, mostly inactive, or drifts in mean weight by more than 50%. Silent
and hyperactive are checked over the whole run and over the last quarter, so a
circuit cannot pass by being active only at the start. See
[docs/BENCHMARKS.md](docs/BENCHMARKS.md) for measured results.

### Test

```text
cargo test
cargo clippy --all-targets
cargo fmt --check
```

### Benchmark

```text
cargo run --release --bin brain-bench -- --steps 1000
```

Defaults: 10,000 neurons, 500,000 synapses, 0.25 ms timestep, STDP on.
Results on the reference machine are in [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

---

## How the neural engine works (short version)

```text
sensory input / external current
              │
              ▼
      LIF neuron state  ──► spike?
              ▲              │
              │              ▼
      delayed synaptic   STDP traces update weights
      currents (CSR)     (pre-before-post / post-before-pre)
              ▲              │
              └──────────────┘
                  next step
```

Each 0.25 ms step:

1. deliver currents scheduled for this step from the delay ring buffer,
2. integrate every LIF neuron and collect spikes,
3. clear one-step external currents and decay synaptic currents,
4. apply STDP using traces from previous steps, then increment traces,
5. schedule outgoing synaptic currents according to each synapse's delay.

Synapses are stored in one packed array. Two CSR index tables give outgoing and
incoming traversal without per-neuron `Vec`s. See
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for equations, data layout, design
decisions, and limitations.

## How the organism works (short version)

```text
hunger / energy / rest ──► receptor gain + background drive
              │
              ▼
   2D world (bounds, lights, food, obstacles, surfaces)
              │
              ▼
   receptor currents (left/right vision, odour, touch) ◄── memory recall
              │
              ▼
   spiking network (receptors → local ⇄ inhibitory → motor pools)
              │
              ▼
   filtered motor rates → forward / left-right drive
              │
              ▼
   2D body physics (speed, turn rate, position)
              │
              ├── collision resolves position against bounds/obstacles
              ├── body pose feeds the next world sample
              ├── movement activity feeds hunger / energy / rest
              ├── world food depletes and regrows over time
              └── food contact raises reward and stores the source position
```

Each 0.25 ms step applies survival gain, samples the world at the body pose,
injects receptor currents, adds remembered-food currents to the visual pools,
steps the network, filters motor spikes, decodes the drive, and integrates the
body. Collision then corrects the pose and damps velocity without changing
heading. Feeding requires contact with a food source; digestion, hunger, energy,
and rest update from this step's activity, and food regrows toward capacity.
Food and rest raise a decaying reward trace that scales excitatory STDP, and a
meal encodes the source position into spatial memory, which decays while awake
and consolidates during rest. Motor spikes are the only source of movement; there
is no scripted path, no direct sensor-to-body shortcut, no memory-to-motor
shortcut, and no survival-to-motor shortcut.

## Project layout

```text
src/
  main.rs                 multi-scale circuit demo and inspection
  lib.rs                  public crate surface
  circuit.rs              reusable three-group circuit, drive, group scaling
  body.rs                 2D body physics and motor drive integration
  senses.rs               receptor encoding (sensor frame → currents)
  world.rs                bounds, lights, food, obstacles, surfaces, collision
  survival.rs             hunger, energy, feeding, rest, metabolism
  memory.rs               spatial food memory, decay, consolidation, recall
  organism.rs             nine-group organism, world sampling, motor readout
  monitoring.rs           snapshots, connectivity, weights, activity traces
  rng.rs                  deterministic xorshift64* RNG
  brain/
    neuron.rs             LIF parameters and neuron kinds
    synapse.rs            directed, delayed, signed synapses
    plasticity.rs         STDP rule and soft bounds
    learning.rs           learning config and counters
    network.rs            SoA simulation, CSR, delays, STDP integration
  bin/
    brain_bench.rs        10k-neuron / 500k-synapse benchmark
    stability.rs          multi-seed stability sweep
    organism.rs           closed-loop world, survival, learning, memory demo
    conditioning.rs       rewarded vs control odour-conditioning demo
tests/
  neural_network.rs       public-API behavioural specification
docs/
  ARCHITECTURE.md         implementation and scientific notes
  BENCHMARKS.md           measured results and methodology
  ROADMAP.md              phase status and next milestones
```

## Performance snapshot

Measured on the target-class machine (AMD Ryzen 5 3400G, Windows 10/11,
release build, single thread):

| Configuration | Result |
| --- | --- |
| 100 neurons, 2,045 synapses | ~1.20M steps/s, ~300× real time |
| 1,000 neurons, 21,120 synapses | ~110k–130k steps/s, ~30× real time |
| 10,000 neurons, 211,994 synapses (phase 2 circuit) | ~8k–9k steps/s, ~2× real time |
| 10,000 neurons, 500,000 synapses (dense phase 1 benchmark) | ~0.062 ms/step, ~16.2k steps/s, ~4.1× real time |
| 100-neuron organism, 16.1k synapses | ~875k steps/s, ~219× real time, 0.07 MiB |
| 1,000-neuron organism, 16.1k synapses | ~165k–172k steps/s, ~41–43× real time, 0.67 MiB |
| 1,000-neuron organism, reward + memory (phase 5) | ~137k–148k steps/s, ~34–37× real time, 0.67 MiB |
| 1,000-neuron organism, world + food + collision (phase 6) | ~78k–186k steps/s, ~20–47× real time, 0.67 MiB |
| 10,000-neuron organism, 158.4k synapses | ~12k steps/s, ~3.0× real time, 8.24 MiB |

The organism rows include sensor sampling, survival updates, the closed-loop
body update, and STDP. The phase-5 rows also include reward-trace decay, memory
recall injection, and memory maintenance. The phase-6 rows add world sampling
(light occlusion, odour summation, touch proximity), collision resolution, food
depletion/regrowth, and multi-source feeding. These scalar and small-vector
operations are not profiled separately; phase 8 will do that. The 10,000-neuron
circuit row is a sparsely wired circuit with the same expected in-degree as the
100-neuron reference, not the 500k-synapse stress benchmark. Both are useful: one
answers “does the circuit scale?”, the other answers “how fast is the engine at
the upper synapse target?”. Details and caveats:
[docs/BENCHMARKS.md](docs/BENCHMARKS.md).

These are engineering measurements, not biological claims. The 1 GB RAM budget
is far from exhausted. GPU acceleration is not used or needed yet.

## Scientific honesty

- The neuron is a **leaky integrate-and-fire unit**, not a biophysical
  Hodgkin–Huxley cell. It has no dendrites, ion channels, or adaptation.
- Synapses are **current-based** with a single exponential decay. They are not
  conductance-based and have no short-term plasticity.
- STDP is a **reduced pair rule** with soft bounds. Inhibitory synapses use the
  same magnitude rule as excitatory synapses, which is a documented
  simplification; biological inhibitory plasticity differs. Reward scales only
  excitatory updates, so inhibitory learning stays unmodulated by design.
- Reward modulation is a **reduced three-factor STDP rule**, not a dopamine
  model or a reinforcement-learning agent. One scalar trace decays and is raised
  by food and rest; it multiplies excitatory potentiation and depression. There
  is no value function, policy, per-synapse eligibility trace, or credit
  assignment beyond that scalar.
- Spatial memory stores **one food position plus a scalar strength**. It is not a
  cognitive map, episode memory, or map learning. Recall adds currents to the
  visual receptor pools and never writes a motor command. Sleep consolidation is
  a scalar maintenance rule, not sleep staging.
- The odour-conditioning demo is a **reduced pairing paradigm**. It measures a
  change in a sparse odour → forward projection and a noisy behavioural probe; it
  is not evidence that the fly represents food, odour identity, or a goal.
- Synaptic delays are whole simulation steps.
- The circuit's sensory drive is an **input to the network**, not a scripted
  behaviour. There is no scripted walking, food seeking, or "AI".
- The senses are **synthetic receptor currents** sampled from a reduced 2D world.
  There are no images, no odour diffusion or plume, and no object recognition.
  Light is a scalar per eye with binary occlusion; odour is a summed scalar with
  fixed wall leakage; touch is a proximity scalar with no direction or force.
- The world is a **reduced environment**, not a physical simulation. Obstacles
  are circles or axis-aligned rectangles; collision is positional correction plus
  speed damping, not impulse physics. Food is a scalar amount per source, and
  surfaces can be felt but not landed on or gripped.
- The motor readout is a **filtered spike-rate decode**, not a muscle,
  biomechanical wing model, or flight aerodynamics.
- Survival is a **reduced physiological model**, not a metabolic or
  endocrine simulation. Hunger and energy are scalar state variables; feeding is
  contact with a food source; rest is a homeostatic state with hysteresis, not a
  full sleep architecture. Survival changes receptor gain and background drive,
  so the brain still decides what to do; it never writes a motor command.
- The lateralised visual wiring is **hand-designed**, not learned. It is a
  reflex-like sensorimotor pathway, and its exact strengths are tuning choices.
- Body physics is a **point mass with linear/angular drag**, not articulated
  biomechanics. Phase 6 adds only simple bounds/obstacle collision.
- No LLM is involved anywhere.
- Group proportions and connection probabilities are scaled with network size
  so the expected in-degree stays comparable. This is an engineering choice for
  comparable dynamics, not a biological claim.
- No homeostatic scaling is implemented. Measured mean-weight drift stays low
  over the tested runs (about +5.5% after 300 simulated seconds), but hours-long
  drift has not been ruled out. See [docs/BENCHMARKS.md](docs/BENCHMARKS.md).
- The 10,000-neuron circuit is the phase-2 engineering target, not a claim of
  biological equivalence to a real fly brain.

## Roadmap

- [x] **Phase 1 — Foundation:** Rust project, simulation loop, LIF neurons,
  synapses, basic network, 100-neuron demo, tests, inspection, docs.
- [x] **Phase 2 — Neural engine:** reusable 100/1k/10k circuit, group
  proportions and in-degree scaling, group-level inspection, multi-seed
  stability sweep, 10k multi-minute validation, tuning notes, docs.
- [x] **Phase 3 — Organism:** body model, 2D movement, motor readout, senses.
- [x] **Phase 4 — Survival:** hunger, energy, feeding, rest/sleep, metabolism.
- [x] **Phase 5 — Learning and memory:** reward-modulated STDP, spatial food
  memory, odour conditioning, memory maintenance across rest.
- [x] **Phase 6 — Environment:** bounded 2D world, distributed depleting and
  regrowing food, lights with occlusion, obstacles, surfaces, touch, collision,
  and world-state ownership/snapshots.
- [ ] **Phase 7 — Desktop:** transparent borderless overlay, click-through,
  pause/hide, startup, persistence, optional dashboard.
- [ ] **Phase 8 — Optimization:** profiling, long-run stability, memory and
  rendering optimisation.

Phases 2–6 are complete. Their acceptance evidence, tuning assumptions, and open
limitations are recorded in [docs/ROADMAP.md](docs/ROADMAP.md).

## Documentation

- [Architecture and neural model](docs/ARCHITECTURE.md)
- [Benchmarks and methodology](docs/BENCHMARKS.md)
- [Roadmap and phase acceptance criteria](docs/ROADMAP.md)

## Repository

<https://github.com/garfieldOnTop/Fly>

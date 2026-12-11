# Desktop Fly

One autonomous, biologically inspired digital fruit fly that will live on the
Windows desktop.

> **Status: Phase 1 complete — neural substrate.**
> The repository currently contains a working spiking neural network, a
> 100-neuron demo, STDP learning, tests, and benchmarks.
> There is **no fly body, environment, or desktop overlay yet**. Those are
> later phases and are marked as TODO below.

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
- **Deterministic simulation** from a seed, with a small built-in RNG.
- **100-neuron demo** (12 sensory, 63 local excitatory, 25 inhibitory) with an
  ASCII spike raster, group firing rates, input-response table, and an activity
  sparkline.
- **10,000-neuron / 500,000-synapse benchmark** with timing and memory report.
- **34 automated tests** covering LIF integration, firing/reset/refractory,
  synaptic sign, delay timing, current decay, STDP order and bounds, CSR wiring,
  RNG determinism, and validation errors.
- **Zero external crate dependencies** in phase 1. Dependencies will be added
  only when a phase needs them.
- **No `unsafe` code** (`#![forbid(unsafe_code)]`).

## Explicitly not implemented yet

These are TODO, not hidden or faked:

| Area | Status |
| --- | --- |
| Fly body, 2D physics, movement, animation | TODO — phase 3 |
| Vision, smell, touch | TODO — phase 3 |
| Hunger, energy, sleep, metabolism | TODO — phase 4 |
| Reward learning, spatial/associative memory | TODO — phase 5 |
| World, food, obstacles, lighting | TODO — phase 6 |
| Transparent desktop window, click-through, startup | TODO — phase 7 |
| Persistence and versioned saves | TODO — phase 7 |
| egui developer dashboard | TODO — phase 7/8 |
| Rayon parallelism, GPU rendering, optimizations | TODO — phase 8 |
| Fly sprite assets | TODO — phase 3 |

The neural engine has **no rendering or Windows dependency**. It can be tested
headlessly and embedded in the later desktop shell.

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

Useful options:

```text
cargo run --release -- --duration 10 --seed 7
cargo run --release -- --duration 2 --no-plasticity
cargo run --release -- --help
```

`--no-plasticity` freezes STDP and is useful for comparing behaviour with and
without learning.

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

## Project layout

```text
src/
  main.rs                 100-neuron inspectable demo
  lib.rs                  public crate surface
  rng.rs                  deterministic xorshift64* RNG
  brain/
    neuron.rs             LIF parameters and neuron kinds
    synapse.rs            directed, delayed, signed synapses
    plasticity.rs         STDP rule and soft bounds
    learning.rs           learning config and counters
    network.rs            SoA simulation, CSR, delays, STDP integration
  bin/
    brain_bench.rs        10k-neuron / 500k-synapse benchmark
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
| 100 neurons, 2,045 synapses | ~1.07M steps/s, ~269× real time |
| 10,000 neurons, 500,000 synapses | ~0.062 ms/step, ~16.2k steps/s, ~4.1× real time |
| Heap estimate at 10k/500k | ~12.9 MiB |

These are engineering measurements, not biological claims. The 1 GB RAM budget
is far from exhausted. GPU acceleration is not used or needed yet. Details and
caveats: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

## Scientific honesty

- The neuron is a **leaky integrate-and-fire unit**, not a biophysical
  Hodgkin–Huxley cell. It has no dendrites, ion channels, or adaptation.
- Synapses are **current-based** with a single exponential decay. They are not
  conductance-based and have no short-term plasticity.
- STDP is a **reduced pair rule** with soft bounds. Inhibitory synapses use the
  same magnitude rule as excitatory synapses, which is a documented
  simplification; biological inhibitory plasticity differs.
- Synaptic delays are whole simulation steps.
- The 100-neuron demo's sensory drive is an **input to the network**, not a
  scripted behaviour. There is no scripted walking, food seeking, or "AI".
- No LLM is involved anywhere.
- The 10,000-neuron network is the phase-1 engineering target, not a claim of
  biological equivalence to a real fly brain.

## Roadmap

- [x] **Phase 1 — Foundation:** Rust project, simulation loop, LIF neurons,
  synapses, basic network, 100-neuron demo, tests, inspection, docs.
- [ ] **Phase 2 — Neural engine:** groups, E/I balance, STDP, and a 10k/500k
  benchmark are already exercised. Remaining: a dedicated 1,000-neuron
  behavioural validation, group-level inspection, and tuning before organism
  work begins.
- [ ] **Phase 3 — Organism:** body model, 2D movement, motor readout, senses.
- [ ] **Phase 4 — Survival:** hunger, energy, feeding, rest/sleep, metabolism.
- [ ] **Phase 5 — Learning:** reward modulation, spatial and food memory,
  associative learning, behavioural adaptation.
- [ ] **Phase 6 — Environment:** world, food, obstacles, surfaces, light,
  sensory encoding.
- [ ] **Phase 7 — Desktop:** transparent borderless overlay, click-through,
  pause/hide, startup, persistence, optional dashboard.
- [ ] **Phase 8 — Optimization:** profiling, long-run stability, memory and
  rendering optimisation.

Phase 2's benchmark target is already exercised by the phase-1 benchmark; its
remaining work is the task-level validation described in
[docs/ROADMAP.md](docs/ROADMAP.md).

## Documentation

- [Architecture and neural model](docs/ARCHITECTURE.md)
- [Benchmarks and methodology](docs/BENCHMARKS.md)
- [Roadmap and phase acceptance criteria](docs/ROADMAP.md)

## Repository

<https://github.com/garfieldOnTop/Fly>

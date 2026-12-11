# Benchmarks — Phases 1–2

These are engineering measurements of the neural engine, not biological claims
and not a guarantee for other machines. Re-run them on the machine that matters.

## Environment

| Item | Value |
| --- | --- |
| CPU | AMD Ryzen 5 3400G (4 cores / 8 threads) |
| RAM | 16 GB DDR4 |
| OS | Windows 10/11 |
| Storage | SSD |
| Rust | stable 1.100.1 |
| Toolchain | `stable-x86_64-pc-windows-gnu` with WinLibs MinGW-w64 |
| Profile | `--release` (opt-level 3, thin LTO, 1 codegen unit) |
| Threads | 1 (the engine is single-threaded) |

This is the hardware class named in the project brief. GPU acceleration is not
used; the benchmark is CPU-only.

## Reproduce

```text
cargo run --release --bin brain-bench -- --steps 5000
cargo run --release --bin brain-bench -- --steps 5000 --no-plasticity
cargo run --release --bin brain-stability -- --neurons 1000 --seeds 10 --duration 60
cargo run --release --bin brain-stability -- --neurons 10000 --seeds 3 --duration 180
cargo run --release --bin brain-stability -- --neurons 1000 --seeds 3 --duration 60 --no-plasticity
```

The benchmark:

1. builds a network with the requested neuron/synapse counts,
2. random-wires it (duplicate pairs are allowed, autapses are not),
3. applies a Poisson drive of about 3 Hz to a random subset of neurons each step,
4. runs 100 warm-up steps,
5. times 5,000 steps including input generation and STDP.

It reports wall time, time per step, neuron-updates per second, simulated time,
mean firing rate, memory estimate, and STDP counters.

The stability sweep builds the phase-2 three-group circuit, applies tonic and
Poisson drive, stimulates for 2 s every 10 s, and checks silence,
hyperactivity, active fraction, and weight drift.

## Results — default 10,000 neurons / 500,000 synapses

Timestep 0.25 ms, 50 synapses per neuron on average, warm-up excluded.
Measured sequentially (not while another build or benchmark was running).

### STDP on

| Metric | Result |
| --- | --- |
| Build time | 0.024 s |
| Wall time for 5,000 steps | 0.308 s |
| Time per step | **0.062 ms** |
| Steps per second | **16,225** |
| Neuron-updates per second | 162.3 million |
| Simulated time | 1.25 s |
| Real-time factor | **4.06×** |
| Spikes | 36,160 (7.2 per step) |
| Mean firing rate | 2.89 Hz |
| Heap estimate | **12.88 MiB** |
| STDP updates | 2,679,651 |

### STDP off

| Metric | Result |
| --- | --- |
| Wall time for 5,000 steps | 0.209 s |
| Time per step | **0.042 ms** |
| Steps per second | **23,950** |
| Real-time factor | **5.99×** |
| Spikes | 36,159 |
| Mean firing rate | 2.89 Hz |
| Heap estimate | 12.88 MiB |

STDP nearly doubles the per-step cost at this firing rate (36k spikes →
about 2.7M weight updates). That is expected: every spike walks both its
outgoing and incoming CSR ranges. It is still comfortably real-time.

## Results — phase-1 100-neuron demo

```text
cargo run --release -- --duration 2
```

| Metric | Result |
| --- | --- |
| Neurons | 100 (12 sensory, 63 local E, 25 inhibitory) |
| Synapses | 2,045 |
| Steps | 8,000 (2 s at 0.25 ms) |
| Time per step | ~0.0009 ms (1.07M steps/s) |
| Real-time factor | ~269× |
| Heap estimate | 0.08 MiB |
| Mean rates | sensory 40.0 Hz, local 7.2 Hz, inhibitory 8.2 Hz |
| Input response | sensory 2.5×, local 2.2×, inhibitory 3.0× |

The input-response ratio compares the 0.5–1.5 s high-drive window with the rest
of the run. It is a property of the driven circuit, not a scripted behaviour.

## Long-run stability check (phase 1 reference)

A 300 s simulation (`--duration 300`) with STDP on:

| Metric | Start | After 300 s |
| --- | --- | --- |
| Mean weight | 12.12 mV | 12.75 mV |
| Min weight | 3.11 mV | 3.27 mV |
| Max weight | 33.99 mV | 33.98 mV |
| Mean rates | — | sensory 24.9 Hz, local 5.8 Hz, inhibitory 6.9 Hz |

The soft bounds and E/I balance keep the circuit active without weight collapse
or saturation. This is a stability check, not proof of long-term biological
validity. Thousands of seconds and multiple seeds still need testing in phase 8.

## Results — phase-2 three-group circuit

These runs use the reusable circuit, not the random benchmark network. The
100-neuron circuit is 12 sensory / 63 local / 25 inhibitory; the 1,000-neuron
circuit is 120 / 630 / 250; the 10,000-neuron circuit is 1,200 / 6,300 / 2,500.
Connection probabilities scale with `100 / N`, so expected in-degree stays near
the 100-neuron reference.

### Demo runs

```text
cargo run --release --bin desktop-fly -- --neurons 100  --duration 10 --no-raster
cargo run --release --bin desktop-fly -- --neurons 1000 --duration 10 --no-raster
cargo run --release --bin desktop-fly -- --neurons 10000 --duration 1 --no-raster
```

| Metric | 100 neurons | 1,000 neurons | 10,000 neurons |
| --- | --- | --- | --- |
| Synapses | 2,045 | 21,120 | 211,994 |
| Avg outgoing / neuron | 20.45 | 21.12 | 21.20 |
| Duration | 10 s | 10 s | 1 s |
| Steps/s | 1,203,583 | 118,180 | 8,692 |
| Real-time factor | 300.9× | 29.5× | 2.2× |
| Heap estimate | 0.08 MiB | 0.97 MiB | 8.67 MiB |
| Mean rate | 8.52 Hz | 9.57 Hz | 12.14 Hz |
| Sensory rate | 26.97 Hz | 27.94 Hz | 41.27 Hz |
| Local rate | 6.22 Hz | 8.12 Hz | 8.12 Hz |
| Inhibitory rate | 5.44 Hz | 4.42 Hz | 8.27 Hz |
| Mean weight drift | +0.4% | +0.5% | — |

The 10,000-neuron demo is only 1 s long, so its “active” count (84%) includes
neurons that have not yet had time to spike and its sensory rate reflects the
first 0.5 s stimulus window. The 60 s and 180 s stability runs below are the
meaningful long-horizon measurements.

### Multi-seed stability sweep

`brain-stability` starts a fresh circuit for each seed and applies a 2 s
high-drive window every 10 s. Criteria: mean rate 0.1–40 Hz, every group
≤ 80 Hz, ≥ 10% active neurons, mean weight within ±50% of initial.

| Run | Seeds × duration | Stable | Mean rate | Last quarter | Sensory | Local | Inhibitory | Active | Weight drift | Steps/s | Wall |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1k baseline | 10 × 60 s | 10/10 | 10.26–10.77 Hz | 10.01–10.53 | 31.5–32.1 | 7.7–8.3 | 6.4–6.8 | 98.0–99.0% | +2.2..+2.4% | 109k–131k | 20.1 s |
| 1k long | 5 × 300 s | 5/5 | 10.95–11.58 Hz | 11.24–11.93 | 32.2–32.8 | 7.7–8.4 | 8.8–9.5 | 98.5–99.3% | +5.2..+5.5% | 109k–120k | 52.1 s |
| 10k short | 3 × 60 s | 3/3 | 10.65–10.79 Hz | 10.42–10.55 | 31.8–32.0 | 8.3–8.4 | 6.5–6.6 | 97.9–98.0% | +2.4% | 8.0k–11.2k | 81.8 s |
| 10k long | 3 × 180 s | 3/3 | 11.11–11.26 Hz | 11.33–11.48 | 32.2–32.4 | 8.3–8.4 | 8.1–8.3 | 98.2–98.4% | +4.5..+4.6% | 8.1k–8.4k | 263.3 s |
| 1k control | 3 × 60 s | 3/3 | 10.16–10.25 Hz | 9.64–9.72 | 31.4–31.5 | 8.1 | 5.2–5.6 | 99.1–99.5% | 0.0% | 192k | 3.8 s |

Rates are per-neuron Hz; group columns show the min–max across seeds. The
control is the same circuit with STDP disabled.

### Homeostasis decision

Homeostatic scaling is **not implemented and not required for phase 2**. The
soft STDP bounds and E/I balance keep the circuit active and bounded across
100–10,000 neurons and up to 300 simulated seconds, without a rescaling pass.
Mean weight drift is small but grows with time (+2.4% at 60 s, +5.5% at 300 s),
so the decision is provisional: hours-long runs in phase 4/8 must re-measure it
and add homeostasis if drift approaches the 50% bound or the stimulus response
disappears. This is a measured decision, not a claim that homeostasis is
unnecessary in biology.

## Interpretation against the phase-1 targets

The brief's initial goals include 10,000 neurons, 250k–500k synapses, 30–60
simulation updates per second, ~1 GB RAM, and lightweight rendering.

| Target | Phase-1 status |
| --- | --- |
| 10,000 neurons | Benchmarked |
| 250k–500k synapses | 500k benchmarked |
| 30–60 updates/s | Exceeded at the neural-step level (16k steps/s); rendering and desktop overhead are not implemented yet |
| ~1 GB RAM | ~13 MiB for the network at 10k/500k |
| Lightweight rendering | Not implemented (phase 3/7) |

At `dt = 0.25 ms`, real-time simulation needs 4,000 steps/s. The network achieves
about 16.2k steps/s with STDP, so there is roughly 4× headroom before accounting
for the body, senses, rendering, and desktop integration. That headroom will
shrink when those layers exist; phase 8 will profile the whole application.

## Caveats

- The benchmark network is randomly wired and not biologically tuned. Its
  firing rate (2.89 Hz) is an artefact of the drive and random weights.
- Duplicate synapses between the same pair are allowed, so the network is not
  guaranteed to be a simple graph.
- The benchmark times input generation together with the step. The 100-neuron
  demo also includes terminal raster bookkeeping outside the timer.
- Wall time varies with background load, CPU frequency, and thermal state. The
  numbers above are representative, not exact.
- `f32` operations and `exp` calls can differ slightly across platforms.
- Timing 5,000 steps (1.25 s simulated) is enough for phase 1 but not a
  substitute for long-duration profiling.

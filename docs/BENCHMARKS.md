# Benchmarks — Phase 1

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
```

The benchmark:

1. builds a network with the requested neuron/synapse counts,
2. random-wires it (duplicate pairs are allowed, autapses are not),
3. applies a Poisson drive of about 3 Hz to a random subset of neurons each step,
4. runs 100 warm-up steps,
5. times 5,000 steps including input generation and STDP.

It reports wall time, time per step, neuron-updates per second, simulated time,
mean firing rate, memory estimate, and STDP counters.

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

## Results — 100-neuron demo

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

## Long-run stability check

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

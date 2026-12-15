# Benchmarks — Phases 1–8

These are engineering measurements of the neural engine and the desktop
application, not biological claims and not a guarantee for other machines.
Re-run them on the machine that matters.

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
cargo run --release --bin fly-organism -- --neurons 1000 --duration 20
cargo run --release --bin fly-organism -- --neurons 1000 --duration 300
cargo run --release --bin fly-organism -- --neurons 1000 --duration 20 --no-plasticity
cargo run --release --bin fly-organism -- --neurons 1000 --duration 60 --food-at-light
cargo run --release --bin fly-organism -- --neurons 1000 --duration 60 --food-at-light --no-reward
cargo run --release --bin fly-organism -- --neurons 1000 --duration 60 --food-at-light --no-memory
cargo run --release --bin fly-organism -- --neurons 1000 --duration 60
cargo run --release --bin fly-organism -- --neurons 1000 --duration 60 --no-food
cargo run --release --bin fly-organism -- --neurons 1000 --duration 180 --no-food
cargo run --release --bin fly-conditioning
cargo run --release --bin fly-conditioning -- --trials 12 --train-steps 20
cargo run --release --bin fly-profile -- --neurons 1000 --seconds 60
cargo run --release --bin fly-profile -- --neurons 10000 --seconds 20 --phase-repeats 3
cargo run --release --bin fly-profile -- --soak --neurons 1000 --seconds 3600 --seeds 2 --check-every 40000
cargo run --release --bin fly-profile -- --soak --neurons 10000 --seconds 60 --seeds 1
cargo run --release --bin fly-desktop -- --frames 180 --fps 60 --stats --stats-interval 0.5 --no-load --no-save --console
cargo run --release --bin fly-desktop -- --neurons 10000 --frames 180 --fps 60 --stats --stats-interval 0.5 --no-load --no-save --console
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

The organism runs the nine-group circuit closed-loop: world sampling, receptor
currents, network step, motor filtering, body integration, collision, feeding,
survival, reward, and memory all occur inside or around the timed loop. The timed
region is `organism.step`; terminal rendering is outside it.

The phase-8 profiler (`fly-profile`) times the whole closed loop, repeats a
phase-by-phase replica of the public step sequence, and reports the fastest pass.
It also measures save/load size and timing. Its soak mode runs one organism per
seed for a long simulated duration and fails on non-finite state, out-of-range
physiology or memory, or collapsed/exploded mean weight. The desktop
instrumentation (`fly-desktop --stats`) samples render FPS, simulation steps per
second, real-time factor, render/frame milliseconds, process working set, and
network heap.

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

## Results — phase-3 organism (closed loop)

These runs include sensor sampling, the spiking network, motor filtering, body
integration, and STDP. Default scene: light `(250, 180)`, odour `(-200, 220)`,
touch surface `x = 400`. The fly starts at the origin facing positive x.

```text
cargo run --release --bin fly-organism -- --neurons N --duration 20
```

| Metric | 100 neurons | 1,000 neurons | 10,000 neurons |
| --- | --- | --- | --- |
| Synapses | 16,142 | 16,123 | 158,401 |
| Steps | 80,000 | 80,000 | 80,000 |
| Steps/s | 856,762 | 160k–185k | 14,990 |
| Real-time factor | 214.2× | 40–46× | 3.7× |
| Heap estimate | 0.07 MiB | 0.67 MiB | 8.24 MiB |
| Final position | (258.9, 170.9) | (237.3, 150.6) | (256.7, 92.9) |
| Path length | 342.4 | 492.5 | 449.4 |
| Net displacement | 310.3 | 281.1 | 273.0 |
| Forward motor mean | 11.08 Hz | 16.61 Hz | 15.84 Hz |
| Left motor mean | 11.20 Hz | 15.60 Hz | 11.22 Hz |
| Right motor mean | 10.92 Hz | 13.04 Hz | 12.27 Hz |

The light is at `(250, 180)`, so all three scales end within roughly 10–90 world
units of it. The path is not scripted: the heading changes because left/right
motor rates differ, and those rates differ because the visual receptor pools
receive different currents as the body turns.

Representative 1,000-neuron group rates over 20 s: vision left ~15.8 Hz, vision
right ~17.3 Hz, local ~15.9 Hz, inhibitory ~13.8 Hz, motor forward ~17.4 Hz,
motor left ~15.7 Hz, motor right ~14.7 Hz.

### 300 s run

`cargo run --release --bin fly-organism -- --neurons 1000 --duration 300`:

| Metric | Result |
| --- | --- |
| Steps | 1,200,000 |
| Wall time | 6.48 s |
| Steps/s | 185,315 |
| Real-time factor | 46.3× |
| Path length | 10,156 world units |
| Final position | (263.9, 228.0) — still near the light |
| Local rate | 16.53 Hz |
| Inhibitory rate | 15.48 Hz |
| Motor forward / left / right | 22.99 / 24.05 / 19.58 Hz |
| Mean weight drift | +9.2% |

Activity does not die and does not run away over 300 s. The fly keeps circling
the light. This is a stability check, not a biological claim.

### Plasticity-off control

The same 20 s, 1,000-neuron run with `--no-plasticity` still reaches the light
(final position about `(267, 195)`, forward motor mean 12.76 Hz). The basic
sensorimotor loop therefore depends on the wired network and receptor input, not
on STDP. STDP changes details and drift, not the existence of the behaviour.

## Results — phase-4 survival

Representative 1,000-neuron, seed 42 runs with the closed-loop demo:

| Run | Result |
| --- | --- |
| 20 s, default food patch | hunger 0.35 → 0.62, energy 0.90 → 0.71, no food reached, path 499.5, ~170k steps/s (42× real time) |
| 60 s, `--food-at-light` | about 10.35 of 12 food units eaten, hunger 0, energy 1.0, path 1,627.7 |
| 180 s, `--no-food` | rest 24.0 s total, hunger 1.0, energy 0.58, path 4,329.1 |

The survival update is a few scalar operations per step with no allocation and
no additional RNG draws. It has not been profiled separately. Repeated 20 s runs
on this machine measured about 165k–172k steps/s at 1,000 neurons and about
12k steps/s at 10,000 neurons. The 10,000-neuron figure is below the ~15k
recorded for phase 3; session-to-session variation is plausible, but phase 8
should isolate the survival and dashboard costs before drawing conclusions.

These runs show that hunger, energy, ingestion, digestion, and rest are wired
into the loop. They are not evidence of optimal foraging, learning, or insect
metabolism.

## Results — phase-5 learning and memory

Phase-5 runs add reward-trace decay, reward-scaled excitatory STDP, memory
recall injection, and memory maintenance to the closed loop. The learning and
memory updates are scalar and do not add RNG draws.

### Organism runs

Representative 1,000-neuron, seed 42 runs with the closed-loop demo:

| Run | Result |
| --- | --- |
| 20 s, default | no food reached, reward trace 0.000, memory none, 137,346 steps/s (34.3× real time), 0.67 MiB |
| 60 s, `--food-at-light` | 12.03 of 12 food units eaten, memory `(250, 180)` strength 0.93, recall L 13.23 / R 1.18 mV, 19,207,197 rewarded updates, 143,048 steps/s (35.8×) |
| 180 s, `--no-food` | rest 24.0 s, no phantom memory after the fix, 12,062,365 rewarded updates from rest, 147,542 steps/s (36.9×) |
| 60 s, `--food-at-light --no-reward` | 11.73 units eaten, reward trace 0.000, 0 rewarded updates, memory still forms at strength 0.99 |
| 60 s, `--food-at-light --no-memory` | 10.70 units eaten, reward trace 0.407, 16,222,632 rewarded updates, memory none |

The rewarded-update counters are large because the default reward trace has a
1,000 ms time constant and stays positive across many steps once food is found.
This is a property of a global gate, not evidence that 19 million separate
associations were learned. The `--no-reward` and `--no-memory` runs confirm that
the two systems can be isolated: memory forms without reward, and reward works
without memory.

### Odour-conditioning demo

`fly-conditioning` builds two organisms with identical wiring and pairing; only
the rewarded run receives reward at the forward burst. Each probe measures the
mean forward-motor response to odour alone with learning disabled.

Representative output (1,000 neurons, 8 trials, 20 pairing steps, seed 42):

| Trial | Rewarded pre | Rewarded post | Control pre | Control post |
| --- | --- | --- | --- | --- |
| 1 | 6.421 Hz | 38.609 Hz | 6.421 Hz | 38.549 Hz |
| 2 | 38.609 | 60.613 | 38.549 | 60.475 |
| 3 | 60.613 | 75.292 | 60.475 | 74.793 |
| 4 | 75.292 | 85.672 | 74.793 | 84.852 |
| 5 | 85.672 | 92.975 | 84.852 | 91.738 |
| 6 | 92.975 | 97.726 | 91.738 | 95.815 |
| 7 | 97.726 | 101.804 | 95.815 | 98.651 |
| 8 | 101.804 | 103.981 | 98.651 | 100.182 |

Final direct odour → forward weight: **13.159 mV** (rewarded) versus
**11.768 mV** (control) over 40 synapses. Rewarded updates: 18,731 versus 0.
Both runs adapt through ordinary STDP; the rewarded run is consistently ahead in
the late trials and its direct pathway is about 12% stronger.

The probe should be read as a noisy behavioural indicator, not a precise
effect size: the direct projection is sparse, and the response is influenced by
the rest of the relay. The pathway-weight comparison is the stronger
measurement.

The conditioning demo processes about 2,800 simulated steps plus construction
and probe bookkeeping; it runs in well under a second of engine time on the
reference machine. It is a teaching/demonstration program, not a throughput
benchmark.

## Results — phase-6 world

Phase-6 runs replace the placeholder scene with a bounded world. Each step now
samples light with obstacle occlusion, sums odour from live food sources, computes
touch proximity, resolves collision, feeds from every source in contact, and
regrows food. These operations do not add RNG draws.

Representative 1,000-neuron, seed 42 runs with the closed-loop demo:

| Run | Result |
| --- | --- |
| 20 s, default | no food eaten, 115k–177k steps/s (29–44× real time) |
| 60 s, default | no food eaten, 14.98 of 20 capacity left after regrowth, 150k–179k steps/s (38–45×) |
| 60 s, `--food-at-light` | 14.67 units eaten, memory `(246, 173)` strength 1.00, 27,789,958 rewarded updates, 78k–146k steps/s (20–37×) |
| 60 s, `--food-at-light --no-reward` | 14.71 units eaten, reward trace 0.000, last reward 0.0000, 0 rewarded updates, memory strength 1.00, recall L 8.32 / R 0.52 mV |
| 60 s, `--no-food` | no sources, 0 units eaten, energy 0.34, rest 0 s, 108k–183k steps/s (27–46×) |
| 180 s, `--no-food` | rest 24.0 s, energy 0.55, no phantom memory, 145k–186k steps/s (36–47×) |

The default world starts with 12 food units and 20 units of capacity. Over 60 s
without contact the sources regrow toward capacity, so the "food left 14.98" row
is larger than the starting amount. `--no-food` clears the sources entirely, which
is why regrowth cannot reintroduce food.

The `--food-at-light` cluster places the three sources in an 8-unit ring around
the first light; the remembered position is therefore near, but not exactly at,
the light. The `--no-reward` report now counts only reward the network actually
applied, so it shows a zero applied reward while still forming a memory. The
conditioning demo uses `WorldConfig::empty()` and its results are unchanged from
phase 5: final odour response 103.981 Hz vs 100.182 Hz and direct odour → forward
weight 13.159 mV vs 11.768 mV.

The world adds small per-step loops over lights, food sources, obstacles, and
surfaces. At the default counts these are negligible against the spiking network;
the observed 20–47× real-time range overlaps the phase-5 range and varies by tens
of percent between sessions on this machine. Larger worlds would need spatial
indexing, which is not implemented.

## Results — phase-7 persistence and desktop

Phase 7 does not change the neural hot path. It adds snapshot capture, a binary
save format, and a separate desktop binary. The useful measurements are save
sizes and the fact that rendering and simulation are decoupled.

Save sizes (`save_to_bytes`, `DFLY` v1) at seed 42 after a short run:

| Organism | Synapses | Save size |
| --- | --- | --- |
| 100 neurons | 1,562 | 54,232 bytes (~53 KiB) |
| 1,000 neurons | 16,123 | 535,459 bytes (~523 KiB) |
| 10,000 neurons | 162,589 | 5,360,485 bytes (~5.1 MiB) |

The save is dominated by the packed synapse array (each synapse stores pre, post,
weight, kind, and delay). The network's dynamic arrays and the delay ring add a
bounded amount per neuron and per delay slot. A `.bak` is kept alongside, so the
on-disk footprint is roughly twice the table value after the second save.

Smoke test and determinism:

- `fly-desktop --smoke-test` runs 500 steps at 100 neurons, encodes and decodes a
  53,950-byte save, and asserts identical network and RNG state.
- `--headless --seconds 2` then `--headless --seconds 1` on the same file resumes
  at 3.0 s simulated time in the second process, so cross-process resume works.
- A windowed `--frames 3 --no-save` run creates the layered window, renders three
  frames, and exits cleanly.

Desktop overhead:

- The overlay window is `--size` pixels square (default 96×96). The software
  rasteriser only touches pixels inside each ellipse's bounding box.
- The render loop targets `--fps` (default 60) and advances the simulation by
  wall-clock elapsed time with a per-frame cap (`--max-steps-per-frame`, default
  256 steps), so rendering frame drops do not alter simulation semantics.
- Win32 calls (`UpdateLayeredWindow`, `SetWindowPos`, hotkey registration) run
  once per frame or once at startup; they are not in the neural loop.

These are functional measurements, not a throughput regression: the engine
numbers in the phase-1–6 tables still apply to the simulation itself.

## Results — phase-8 full-application profile

The profiler measures the closed loop, not just the network. Measurements below
are from the target-class machine with a `--release` build. Wall time on this
machine varies by more than 2× with background load, so the whole-step figures
are the best observed and phase shares come from the fastest timed pass of the
reported run.

### Whole-organism throughput

| Organism | Synapses | Time per step | Steps/s | Real time |
| --- | --- | --- | --- | --- |
| 1,000 neurons | 16,123 | 5.99 µs | 166,880 | 41.7× |
| 10,000 neurons | 162,589 | 73.98–83.93 µs | 11,900–13,500 | 3.0–3.4× |

The 1,000-neuron row is the fastest of five 60 s runs. The 10,000-neuron row
combines the best whole-step times from the before/after session; a later run on
a loaded machine measured 118.86 µs (8,413 steps/s), which shows the spread.

### Where the time goes

Shares from the timed replica of the public step sequence. Percentages are
rounded and may not sum to 100.

| Stage | 1,000 neurons | 10,000 neurons |
| --- | --- | --- |
| Network step | 77.3% | 94.6% |
| Background drive | 6.6% | 3.2% |
| World sampling | 6.5% | 0.7% |
| Body integration | 1.5% | 0.3% |
| Receptor injection | 1.4% | 0.5% |
| Collision resolve | 1.3% | 0.2% |
| Feeding | 1.1% | 0.1% |
| Motor readout | 0.9% | 0.2% |
| Memory recall | 0.8% | 0.1% |
| Survival update | 0.8% | 0.1% |
| Food regrowth | 0.7% | <0.1% |
| Survival modulation | 0.7% | <0.1% |
| Memory update | 0.6% | <0.1% |

In the 1,000-neuron pass, the network step was 4.85 µs, background drive 0.41 µs,
and world sampling 0.41 µs out of a 6.28 µs sum. The sum is an optimistic bound:
it is the fastest pass and the replica omits a scalar rest reward. At 10,000
neurons the network is the whole story; world sampling falls below 1% because
its cost is nearly independent of neuron count.

### Optimization before and after

The baseline profile put the network at 82% (1k) and 97% (10k) of the timed
replica, so the network loops were the target. The changes are slice/zip
integration, slice current decay and delivery, and a conditional subtract instead
of a per-synapse modulo. Measured by stashing the network edit and running both
versions in the same session (minimum of three runs each):

| Step | Before | After | Change |
| --- | --- | --- | --- |
| 1k network | 4.58 µs | 2.97 µs | −35% |
| 1k whole organism | 8.25 µs | 6.46 µs | −22% |
| 10k network | 38.84 µs | 27.24 µs | −30% |
| 10k whole organism | 83.93 µs | 73.98 µs | −12% |

A range-input API (`add_external_current_range`) replaced per-neuron tonic and
receptor calls. It did not measurably change background drive (about 3.8 µs per
step at 10k before and after), because that stage is dominated by its Poisson
draws; it was kept as a simpler, validation-once path.

### Persistence

| Organism | Save size | Encode | Decode + rebuild | Atomic write | Load |
| --- | --- | --- | --- | --- | --- |
| 1,000 neurons | 535,463 bytes | 1.6 ms | 4.0 ms | 6.2 ms | 14.7 ms |
| 10,000 neurons | 5,360,461 bytes | 14.6 ms | 206 ms | 43 ms | 212 ms |

Decode is slower than encode because it rebuilds the network and validates the
topology; at 10k a load is a one-time startup cost of about 0.2 s.

### Desktop loop instrumentation

`fly-desktop --stats --stats-interval 0.5` on the target machine:

| Measure | 1,000 neurons | 10,000 neurons |
| --- | --- | --- |
| Render FPS | 60.0–60.6 | 58.3–60.0 |
| Simulation steps/s | 3,990–4,019 | 3,943–4,037 |
| Real-time factor | 1.00× | 0.99–1.01× |
| Render time | 0.27–0.38 ms | 0.25–0.36 ms |
| Frame time (sim + render) | 0.90–1.12 ms | 5.23–6.38 ms |
| Working set | 8.70–8.73 MiB | 14.51–14.56 MiB |
| Network heap estimate | 0.67 MiB | 8.24 MiB |

Example line:

```text
stats: 60.6 fps | 3990 sim steps/s | 1.00x real time | render 0.38 ms | frame 1.12 ms | rss 8.70 MiB | network heap 0.67 MiB | sim 0.5 s
```

The loop targets 60 FPS and advances 0.25 ms per simulation step, so 1.00× real
time is 4,000 steps/s. Both organism sizes meet it with rendering far inside the
16.7 ms frame budget.

### Long-run soak

| Neurons | Seeds | Simulated seconds each | Steps per run | Steps/s | Mean-weight drift | Result |
| --- | --- | --- | --- | --- | --- | --- |
| 1,000 | 3 | 60 | 240,000 | 143,716–162,780 | +5.3 to +5.5% | pass |
| 10,000 | 1 | 60 | 240,000 | 11,235 | +5.4% | pass |
| 1,000 | 2 | 3,600 | 14,400,000 | 134,831–146,727 | +13.6% and +13.9% | pass |

Zero invariant failures across 28.8M simulated steps in the one-hour runs. The
mean weight rises toward a bounded plateau rather than accelerating, and stays
well inside the 0.1×–10× guard. In a separate simulated-hour run (14.4M steps),
working set was sampled every 4 s: it started at 5.16 MiB, stayed at 5.15–5.21
MiB for almost every sample, briefly touched 5.66 MiB around some snapshot
checks, and ended at 5.21 MiB. There is no accumulating per-step growth.

### Budget check

- **Memory:** 8.7 MiB (1k) and 14.6 MiB (10k) working set with the overlay
  running, against a 1 GB budget. The network heap estimate is 0.67 MiB and
  8.24 MiB respectively; the save file is 0.5–5.4 MB.
- **CPU:** at 1.00× real time the simulation needs 4,000 steps/s. That is about
  2.4% of the measured 1k capacity and 30–48% of the measured 10k capacity
  (single core, before background load). Rendering adds about 0.3 ms per 16.7 ms
  frame, or 2%.
- **Rendering:** 60 FPS at both sizes; at 10k the 5–6 ms frame time still leaves
  roughly 10 ms of headroom.

## Target check

The brief's initial goals include 10,000 neurons, 250k–500k synapses, 30–60
simulation updates per second, ~1 GB RAM, and lightweight rendering.

| Target | Status |
| --- | --- |
| 10,000 neurons | Benchmarked; the desktop overlay also runs at 10,000 neurons |
| 250k–500k synapses | 500k benchmarked |
| 30–60 updates/s | Exceeded: the desktop holds 60 FPS and 4,000 simulation steps/s (1.00× real time); engine capacity is ~167k steps/s at 1k and 8.4k–13.5k at 10k |
| ~1 GB RAM | 8.7 MiB working set at 1k and 14.6 MiB at 10k with the overlay; 8.24 MiB network heap and a 5.4 MB save at 10k |
| Lightweight rendering | 0.3 ms of a 16.7 ms frame at both organism sizes (software-rasterised layered overlay) |

At `dt = 0.25 ms`, real-time simulation needs 4,000 steps/s. Before phase 8 the
full 10k closed-loop organism reached about 12–15k steps/s; the optimized network
loops raise that to about 13.5k in the best measured window, and the profiler now
attributes 94.6% of the 10k step to the network, 3.2% to background drive, and
under 1% each to world sampling and the remaining stages. Phase 7's overlay and
whole-state saves run outside the neural timing loop, and the desktop
instrumentation confirms 60 FPS and 1.00× real time at both sizes.

## Caveats

- The benchmark network is randomly wired and not biologically tuned. Its
  firing rate (2.89 Hz) is an artefact of the drive and random weights.
- Duplicate synapses between the same pair are allowed, so the network is not
  guaranteed to be a simple graph.
- The benchmark times input generation together with the step. The 100-neuron
  demo also includes terminal raster bookkeeping outside the timer.
- Wall time varies with background load, CPU frequency, and thermal state. On
  this machine it varied by more than 2× between windows; the numbers above are
  representative, not exact. The profiler repeats its timed phase pass and
  reports the fastest one to reduce (not remove) this bias.
- `f32` operations and `exp` calls can differ slightly across platforms.
- Timing 5,000 steps (1.25 s simulated) is enough for phase 1 but not a
  substitute for long-duration profiling. Phase 8 instead runs 60 s and 3,600 s
  simulated soaks at 1k, and 60 s at 10k.
- The profiler's phase replica times the public step stages separately; it omits
  the scalar rest reward and caches, so the sum of phases is an optimistic bound.
  Whole-step throughput is the authoritative figure.
- Soak checks prove invariant bounds and finite state, not that behaviour is
  correct, interesting, or biologically plausible.
- The organism world is a reduced 2D environment. Its path is a demonstration that
  the loop works, not evidence of navigation or insect cognition. Phase 6 adds
  lights, distributed food, obstacles, surfaces, and collision, but still no
  images, odour diffusion, or articulated biomechanics. Phase 7 adds a small
  software-rendered desktop sprite, not a physics-based fly model. Phase 5
  adds reduced reward learning and memory, but the conditioning probe is noisy and
  does not establish insect-like associative cognition.
- Organism wall time includes world sampling (light, odour, touch), collision,
  food depletion and regrowth, survival updates, motor filtering, body
  integration, reward-trace decay, memory recall, and memory maintenance, so it is
  not directly comparable to the raw network benchmark.
- A live dashboard run throttles to real time by default, so its wall clock says
  nothing about throughput. The demo's final report prints engine time
  separately, measured only around `organism.step`, and derives steps/s and the
  real-time factor from that.

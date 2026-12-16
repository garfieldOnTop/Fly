# Architecture — Phases 1–7

This document explains what is implemented, why it is built this way, and where
the model stops being biological. It is the engineering companion to the code.

## 1. Scope

Phases 1–7 provide a headless spiking neural network, a reusable circuit, a
closed sensorimotor organism, slow survival physiology, reduced learning and
memory, a navigable 2D world, and a Windows desktop overlay with persistent,
versioned saves:

- leaky integrate-and-fire (LIF) neurons,
- delayed excitatory and inhibitory synapses,
- sparse structure-of-arrays (SoA) storage,
- pair-based STDP with soft bounds,
- a reward trace that scales excitatory STDP,
- a three-group circuit that scales from 100 to 10,000 neurons,
- a nine-group organism with vision, odour, and touch receptors,
- filtered motor readout and 2D body physics,
- hunger, energy, feeding, rest, and metabolism as input-side modulation,
- one remembered food position whose recall biases visual receptor input,
- a bounded world with lights, distributed regrowing food, solid obstacles,
  non-solid surfaces, occlusion, touch, and collision,
- deterministic simulation, group-level inspection, and stability tooling,
- a checksummed, atomic save format for the whole organism,
- a transparent, borderless, click-through Windows overlay.

The library (`src/lib.rs`) still contains **no** renderer, Windows code,
persistence-side desktop logic, or dashboard. Saves (`src/save.rs`) are ordinary
library code. Win32 FFI lives only in the `fly-desktop` binary
(`src/bin/desktop/`), which compiles separately from the `#![forbid(unsafe_code)]`
library.

## 2. Layering

```text
binaries (main.rs, brain_bench.rs, stability.rs, organism.rs, conditioning.rs,
          desktop/main.rs)
            │
            ▼
organism (world → senses → spiking network → motor readout → body)
   │        │                         │
   │        ▼                         ▼
   │  circuit (groups, wiring, drive)   monitoring (read-only snapshots)
   │        │
   │        ▼
   │  brain::network  ── simulation loop, CSR, delays, STDP, reward trace
   │     │       │
   │     │       ├── brain::neuron     parameters, kinds
   │     │       ├── brain::synapse    packed connection records
   │     │       ├── brain::plasticity STDP math, soft bounds
   │     │       └── brain::learning   config, reward config, counters
   │     ▼
   │  rng (deterministic xorshift64*)
   ▼
world    (bounds, lights, food, obstacles, surfaces, collision, snapshots)
survival (hunger, energy, feeding, rest, metabolism)
memory   (remembered food position, decay, consolidation, recall)
```

The dependency direction is one-way. `network` knows about neurons, synapses,
plasticity, learning, and the reward trace; `circuit`, `organism`, and `memory`
drive the network; `body`, `senses`, `world`, `survival`, and `memory` are small
leaf models; `monitoring` only reads the network. None of them know about
rendering or Windows.

## 3. Units and conventions

| Quantity | Unit |
| --- | --- |
| Time | milliseconds (ms) |
| Membrane potential | millivolts (mV) |
| Synaptic / external current | mV (already multiplied by membrane resistance) |
| Weight magnitude | mV (current amplitude delivered on a spike) |
| Delay | whole simulation steps |
| Firing rate | Hz (reported only) |

A weight is stored as a non-negative **magnitude** plus an explicit synapse
kind. The effective current is `kind.sign() * weight`. This makes the sign
immutable during learning and prevents an excitatory synapse from silently
becoming inhibitory.

## 4. LIF neuron

### 4.1 Membrane equation

Each neuron integrates

```text
tau_m * dV/dt = -(V - V_rest) + I_syn + I_ext
```

with explicit Euler integration:

```text
V(t+dt) = V(t) + dt / tau_m * (-(V(t) - V_rest) + I_syn(t) + I_ext(t))
```

The result is clamped at `v_min`. If `V >= v_threshold`:

```text
V          <- v_reset
refractory <- refractory_ms
spike      <- emitted at t
```

While `refractory > 0`, the neuron is not integrated and cannot spike; the
remaining time is decremented by `dt`. This is an absolute refractory period.

### 4.2 Synaptic and external currents

Synaptic current is a pool per neuron and decays exponentially:

```text
I_syn(t+dt) = I_syn(t) * exp(-dt / tau_syn)
```

A presynaptic spike adds `signed_weight` to the target's pool after its delay.
Two input APIs exist on purpose:

- `add_external_current` — a current that is present for exactly one step and
  then cleared. It is a direct experimental drive, not a receptor.
- `add_input_pulse` — a decaying pulse added to the synaptic current pool. This
  models a receptor current (for example a photoreceptor) without pretending a
  synapse exists.

Sensory systems in phase 3 should use `add_input_pulse` (or real synapses from
sensory neurons), not scripted motor commands.

### 4.3 Numerical stability

`dt` is limited to `(0, 5] ms`. With the default `tau_m = 20 ms` and
`tau_syn = 5 ms`, `dt = 0.25 ms` gives `dt / tau_m = 0.0125`, far inside the
explicit Euler stability region. The fast inhibitory group has `tau_m = 10 ms`,
still comfortable. Larger timesteps are accepted by the API but reduce accuracy;
they should be validated for a given use case.

### 4.4 The exact single-pulse peak

A current pulse of amplitude `w` decaying with `tau_syn` produces a membrane
peak of approximately

```text
w * tau_syn / (tau_m - tau_syn) * (exp(-t_peak/tau_m) - exp(-t_peak/tau_syn))
t_peak = tau_m * tau_syn / (tau_m - tau_syn) * ln(tau_m / tau_syn)
```

not the naive `w * tau_syn / tau_m`. `NeuronParams::peak_psp_mv` computes the
exact value for `tau_m != tau_syn` and its limit for equal time constants. This
matters when calibrating input amplitudes: with the defaults, a 4 mV pulse peaks
at about 0.63 mV, not 1 mV.

## 5. Synapses and delays

A synapse is a `Copy` record:

```rust
pub struct Synapse {
    pub pre: u32,
    pub post: u32,
    pub weight: f32,       // magnitude >= 0
    pub kind: SynapseKind, // Excitatory | Inhibitory
    pub delay_steps: u16,  // >= 1
}
```

Invariants enforced by `Network::add_synapse`:

- indices are in range;
- weight is finite and non-negative;
- delay is in `1..=max_delay_steps`;
- `pre != post` (no autapses in phase 1);
- synapse kind equals the presynaptic neuron's transmitter type.

Delayed events use a ring buffer of `max_delay_steps × n` floats. If a spike
occurs at step `t` and the current delay cursor is `c` after this step's
delivery, the event is scheduled at

```text
slot = (c + delay_steps - 1) mod max_delay_steps
```

so a delay of 1 step arrives at the next step. The integration test
`delayed_synapse_arrives_after_the_configured_number_of_steps` pins this
behaviour.

The ring buffer is pre-allocated. `add_group` rebuilds it (copying pending
events) because the per-slot stride changes; groups are intended to be added
during setup.

## 6. Data layout and sparse connectivity

Per-neuron state is stored in parallel vectors:

```text
v, i_syn, i_ext, refractory_remaining, last_spike_time,
spike_count, pre_trace, post_trace
```

Synapses are stored once in `Vec<Synapse>`. Two CSR tables index them:

```text
outgoing_offsets[i] .. outgoing_offsets[i+1]  -> synapse indices with pre == i
incoming_offsets[j] .. incoming_offsets[j+1]  -> synapse indices with post == j
```

- Outgoing traversal delivers spikes and applies presynaptic depression.
- Incoming traversal applies postsynaptic potentiation.

The tables are rebuilt lazily after wiring changes (`csr_dirty`) and reused for
all subsequent steps. Rebuilding is O(neurons + synapses), done once.

Why not `Vec<Vec<Synapse>>` per neuron? It allocates one heap object per neuron,
fragments memory, and adds a pointer chase per synapse. Why not a dense matrix?
500,000 synapses out of 100,000,000 possible pairs at 10k neurons is 0.5%
density. CSR is the right representation.

## 7. Simulation step

`Network::step` executes this exact order:

1. **Deliver** the current delay slot into `i_syn`, clear the slot, advance the
   delay cursor.
2. **Integrate** every neuron group with its own parameters; collect spikes.
3. **Clear** one-step `i_ext`; **decay** `i_syn` by each group's `tau_syn`.
4. **Decay** the global reward trace (phase 5).
5. **STDP** (if enabled): decay traces, apply updates using traces from previous
   steps and the current reward trace, then increment traces for the neurons that
   spiked this step.
6. **Schedule** outgoing currents for each spike at its synapse delays.

No allocation happens in this path. `last_spikes` is cleared and reused; the
delay buffer and CSR tables are reused; all neuron state is pre-sized.

Spikes from one step cannot affect targets until at least the next step because
delays are `>= 1`. This avoids order-dependent same-step feedback.

## 8. STDP

### 8.1 Traces

Each neuron has a presynaptic and a postsynaptic trace:

```text
pre_trace_i  <- pre_trace_i  * exp(-dt / tau_plus)
post_trace_j <- post_trace_j * exp(-dt / tau_minus)
```

A spike adds 1.0 to the corresponding trace **after** all spike updates in the
step. This ensures that a pre/post pair occurring in the same step does not
create an arbitrary LTP/LTD decision based on neuron index order.

### 8.2 Pair rule

For each spiking neuron:

- **Depression** on every outgoing synapse `i -> j`, because the target may have
  fired recently:

  ```text
  w <- clamp(w - A_minus * post_trace_j * (w / w_max), 0, w_max)
  ```

- **Potentiation** on every incoming synapse `i -> j`, because the source may
  have fired recently:

  ```text
  w <- clamp(w + A_plus * pre_trace_i * (1 - w / w_max), 0, w_max)
  ```

The `w / w_max` and `(1 - w / w_max)` factors are **soft bounds**. They prevent
runaway saturation without a global rescaling pass:

- depression vanishes as a weight approaches zero;
- potentiation vanishes as a weight approaches its ceiling.

Excitatory and inhibitory ceilings are separate (`20` and `60` by default)
because inhibitory weights must be larger to balance coincidence detection in
this reduced current-based model. A single shared ceiling would either crush
inhibitory synapses or let excitatory ones saturate.

Ordering test coverage:

- pre-before-post grows the weight (`stdp_potentiates_a_pre_before_post_pair`);
- post-before-pre shrinks it (`stdp_depresses_a_post_before_pre_pair`);
- huge increments stay at the bound (`stdp_clamps_weights_at_the_upper_bound`);
- disabling learning freezes weights (`disabling_learning_freezes_weights`).

### 8.3 Reward modulation

Phase 5 adds one global scalar trace, not a per-synapse eligibility trace. The
trace decays every simulation step:

```text
trace <- max(trace * exp(-dt / tau_reward), 0)   clamp to [0, max_trace]
```

`Network::apply_reward(amount)` raises it; food ingestion and rest call it. STDP
scales **excitatory** updates only:

```text
LTP scale = 1 + ltp_gain * trace
LTD scale = 1 + ltd_gain * trace
```

Inhibitory updates use the unmodulated rule, so the excitation/inhibition balance
is not destabilised while an association forms. The rule is a reduced
three-factor STDP: pre/post coincidence supplies the eligibility, the scalar
trace supplies the third factor. It is not a dopamine model, a value function,
or an actor-critic agent.

As with ordinary STDP, the trace is applied during the step's update pass. A
reward that arrives after the pairing can only scale later coincidences; the
1,000 ms default time constant is chosen to bridge a few hundred milliseconds,
not to credit an arbitrarily distant action. The conditioning demo uses a 20 ms
trace and applies reward at the forward burst so the gate is close to the
odour → forward pairing.

### 8.4 Limits

- One pair of time constants for all synapses.
- No triplet STDP, per-synapse eligibility traces, or homeostatic scaling.
- Reward is one scalar for the whole network; there is no spatial or pathway
  specificity beyond which synapses happened to be updating while the trace was
  high.
- Inhibitory STDP is the same magnitude rule as excitatory STDP, and reward does
  not scale it. This is a simplification; phase 5+ could add
  inhibitory-specific rules.
- Weight changes are applied once per simulation step, not at exact spike times.

## 9. Determinism and randomness

All stochastic wiring and the demo's Poisson input use `rng::Rng`, a
xorshift64* generator seeded through SplitMix64. Same seed → same sequence on
every platform (integer operations only; `f32` draws use the high 24 bits).

This matters for:

- reproducible tests and benchmarks,
- debugging a specific network,
- fair before/after comparisons during learning experiments.

## 10. Validation and errors

Public wiring APIs return `NetworkError` with specific variants for:

- invalid timestep / delay window,
- empty or duplicate groups,
- out-of-range neurons,
- invalid weights,
- delay outside the configured window,
- synapse kind mismatch,
- autapses,
- invalid projection parameters,
- invalid neuron/learning parameters,
- non-finite currents.

Groups and synapses are validated at construction, not at simulation time.

## 11. Testing strategy

`cargo test` runs 108 tests:

**Unit tests (89)** cover:

- neuron parameter validation and rheobase,
- exact single-pulse PSP peak (including equal time constants),
- synapse sign and validation,
- STDP parameter validation, trace decay, soft-bound behaviour, weight limits,
- learning and reward configuration validation, reward-trace clamping/decay, and
  counters,
- RNG determinism, ranges, and extremes,
- circuit group proportions, in-degree scaling, determinism, and consistency,
- body integration, drag, speed/turn limits, and angle wrapping,
- sensor clamping, distance attenuation, eye asymmetry, and touch proximity,
- motor filtering, pool normalisation, threshold decoding, and turn sign,
- organism group coverage, determinism, receptor routing, motor-driven motion,
  closed-loop light steering, food-contact feeding, feeding reward, rest reward,
  memory-biased vision and turning, reward-strengthened odour → forward weights,
  collision containment, and organism-level food regrowth,
- spatial memory encoding, saturation, awake decay, sleep preservation,
  lateralised recall, and the no-phantom-memory rule after sleep,
- group snapshots, connectivity matrix, weight summary, and activity traces,
- hunger and energy dynamics, rest hysteresis, digestion, gut capacity, feeding,
  and survival modulation ranges,
- world validation, default determinism, light/odour attenuation, occlusion,
  odour wall leakage, touch proximity, food depletion/regrowth, feeding limits,
  collision push-out, snapshot restore, and unit-interval sampling.

**Binary tests (2)** cover the live world map: grid shape, start/end markers,
optional world bounds, and the `L`/`F`/`#` entity markers.

**Integration tests (17)** use only the public API and specify behaviour:

- subthreshold integration,
- spike reset and refractory blocking,
- exponential synaptic current decay,
- exact delay timing,
- excitatory vs inhibitory current direction,
- STDP potentiation/depression order,
- STDP upper bound,
- disabling learning,
- reward-amplified excitatory LTP against an unrewarded control,
- inhibitory updates left unscaled by reward,
- reward-trace clamping and decay,
- invalid reward-parameter rejection,
- CSR degrees,
- reproducible random wiring,
- invalid wiring rejection,
- one-step external currents.

The STDP order tests caught a reversed trace association during development;
they are intentionally behavioural rather than implementation-coupled.

## 12. Performance decisions

Current decisions (phases 1–6):

- **SoA + packed synapses + CSR.** Cache-friendly, no per-neuron allocation.
- **Pre-allocated delay ring and spike buffer.** No step-time allocation.
- **Single-threaded.** The rules say benchmark before parallelising. On the
  reference Ryzen 5 3400G, 10k neurons / 500k synapses with STDP run at about
  16k steps/s (0.062 ms/step), the 10k phase-2 circuit runs at about 9k steps/s,
  and the 10k organism runs at about 15k steps/s. All are above the real-time
  requirement at `dt = 0.25 ms` (4,000 steps/s). The phase-4 survival update and
  phase-5 reward/memory updates are a few scalar operations per step and do not
  change these figures materially. Rayon would add complexity without a
  demonstrated need yet.
- **No GPU.** Rendering is not implemented; the neural engine is compute-light
  at this scale.
- **`f32` state, `f64` time.** Voltages and weights do not need `f64`; absolute
  simulation time and last-spike times do, so they remain exact enough over
  hours.
- **`u32` spike counts with saturation.** Long sessions cannot overflow into
  zero.

Phase 8 will profile before changing any of this. The 1 GB memory budget is not
close to being challenged (~13 MiB at 10k/500k).

## 13. Deliberate omissions

| Feature | Why it is absent now |
| --- | --- |
| Flying / altitude / landing | Ground locomotion only; flight physics and wings come later. |
| Full sleep architecture / circadian rhythm | Phase 5 consolidates an existing memory during rest; it is not sleep staging. |
| Full reinforcement learning / value function | Phase 5 has one reward scalar and reduced three-factor STDP, not an RL agent. |
| Cognitive map / episode memory | Phase 5 stores one position plus strength; no map or replay. |
| Real vision / odour diffusion / plume | Phase 6 samples scalar light, odour, and touch fields; there is no image, diffusion, or plume. |
| Overlay / click-through | Phase 7; Windows-specific code must stay outside the brain. |
| Saves | Phase 7; versioned format and atomic writes are needed. |
| Dashboard | Phase 7/8; terminal inspection is enough for now. |
| Sprites / animation | Phase 7; phase 3 reports body state as numbers and ASCII. |

## 14. How later phases connect

- **Sensory encoding (phase 3/6, implemented):** phase 6 samples a real world
  with lights, odour sources, and touch geometry and turns it into a sensor
  frame; `senses` maps that frame to receptor-group currents. Sensory information
  must not directly set motor state.
- **Motor decoding (phase 3):** phase 3 filters spikes from three motor pools
  and maps them to forward speed and turn rate. The mapping is physical, not an
  animation script; later phases can add flight, feeding, and rest pools.
- **Motivation and reward (phase 4/5, implemented):** hunger/energy modulate
  sensory gain and background currents, not motor commands. Food and rest raise a
  scalar reward trace that scales excitatory STDP; they still must not call
  `walk_to_food()`.
- **Memory (phase 5, implemented):** one remembered food position and its
  strength bias visual receptor input. It is separate from the network, never
  writes a motor command, and is not a cognitive map. Keep it inside the
  simulation, with no LLM.
- **Persistence (phase 7, implemented):** `save.rs` serializes the configuration,
  weights, traces, membrane state, body, world, survival, memory, motor filter,
  recent outputs, and RNG state with a versioned, checksummed format and an atomic
  `.tmp`→rename write plus a `.bak` fallback.
- **Desktop and dashboard (phase 7/8):** the `fly-desktop` binary owns the Win32
  overlay, hotkeys, and startup entry; it only reads organism state. A read-only
  egui dashboard is still deferred to phase 8. The network already exposes
  per-neuron voltage, spike counts, rates, degrees, weights, and learning
  counters for such a viewer.

## 15. Default parameters

### Excitatory neuron

| Parameter | Value |
| --- | --- |
| `v_rest` | -65 mV |
| `v_reset` | -68 mV |
| `v_threshold` | -50 mV |
| `tau_m` | 20 ms |
| `tau_syn` | 5 ms |
| `refractory_ms` | 2 ms |
| `v_min` | -90 mV |

### Inhibitory neuron

| Parameter | Value |
| --- | --- |
| `v_rest` | -65 mV |
| `v_reset` | -68 mV |
| `v_threshold` | -52 mV |
| `tau_m` | 10 ms |
| `tau_syn` | 3 ms |
| `refractory_ms` | 1 ms |
| `v_min` | -90 mV |

### STDP

| Parameter | Value |
| --- | --- |
| `a_plus` | 0.01 |
| `a_minus` | 0.012 |
| `tau_plus_ms` | 20 ms |
| `tau_minus_ms` | 20 ms |
| `w_max_excitatory` | 20 mV |
| `w_max_inhibitory` | 60 mV |

These are simulation parameters chosen for a stable, active 100-neuron circuit.
They are not measurements from *Drosophila*.

### Survival

| Parameter | Value |
| --- | --- |
| `hunger_rate_per_s` | 0.006 |
| `activity_hunger_rate_per_s` | 0.012 |
| `energy_drain_per_s` | 0.003 |
| `activity_energy_drain_per_s` | 0.010 |
| `rest_recovery_per_s` | 0.05 |
| `rest_enter_energy` / `rest_exit_energy` | 0.25 / 0.65 |
| `metabolism_per_s` | 0.25 food units/s |
| `energy_per_food_unit` | 0.40 |
| `hunger_relief_per_food_unit` | 0.25 |
| `max_gut` | 2.0 food units |
| `hunger_odour_gain` | 0.70 |
| `low_energy_vision_gain` | 0.55 |
| `energy_background_floor` | 0.60 |
| `hunger_background_gain` | 0.30 |
| `rest_background_gain` | 0.45 |
| initial hunger / energy | 0.35 / 0.90 |

A full hunger cycle from 0 to 1 takes roughly 80 s at rest and 55 s at full
activity; a full energy reserve drains in roughly 300 s awake and refills in
about 8 s of rest. These are demo timescales, not measured fly metabolism.

### Reward modulation (phase 5)

| Parameter | Value |
| --- | --- |
| `enabled` | true |
| `tau_ms` | 1,000 ms |
| `max_trace` | 1.0 |
| `ltp_gain` | 2.0 |
| `ltd_gain` | 0.5 |
| `food_reward_per_unit` | 2.0 trace units per food unit |
| `rest_reward_per_s` | 0.5 trace units per second |

### Spatial memory (phase 5)

| Parameter | Value |
| --- | --- |
| `enabled` | true |
| `initial_strength` | 0.25 |
| `learning_rate` | 0.15 per meal (also the position blend rate) |
| `awake_decay_per_s` | 0.01 |
| `sleep_consolidation_per_s` | 0.01 |
| `max_strength` | 1.0 |
| `recall_gain_mv` | 50 mV at full strength |
| eye offset / spread | 0.45 rad / 0.8 rad |

## 16. Known limitations

- Current-based synapses cannot model shunting inhibition or conductance
  saturation.
- No short-term synaptic depression/facilitation.
- No dendritic compartments, adaptation currents, or gap junctions.
- No spatial structure within the network; connectivity is explicitly wired.
- STDP is a reduced pair rule and can still drift under persistent correlation.
- The demo's "sensory" group is driven by synthetic Poisson input, not a real
  visual or chemical world.
- The 100-neuron circuit is a demonstration of the substrate, not a model of a
  fly brain.
- No homeostatic scaling is implemented; long-run drift is measured, not solved.
- Reward is one scalar trace, so credit assignment is coarse: any excitatory
  synapse updating while the trace is high is affected, not only the synapses
  responsible for the outcome.
- The reward trace decays on simulation time. Because the demo's trials are short
  in simulated milliseconds, a long `tau_ms` persists across many trials; the
  conditioning demo uses a short trace to keep the gate local.
- Spatial memory is one position and one strength. It cannot store several food
  sites, an odour identity, or a route, and it does not model reconsolidation.
- Memory recall is a visual current, so it can only bias behaviour through the
  existing visual pathway. It cannot trigger a turn on its own.
- Sleep consolidation is a scalar rule applied during the rest state; there is no
  sleep staging, replay, or circadian control.
- The conditioning demo's behavioural probe is noisy because the direct
  odour → forward projection is sparse. The pathway-weight comparison is the
  stronger measurement and is reported alongside it.

These limitations are intentional at this stage. They should be addressed only
when the relevant phase needs them, with tests and benchmarks.

## 17. Phase 2 circuit, drive, and monitoring

### 17.1 Three-group circuit

`circuit::build_circuit` builds the same code path at every scale. Group sizes
keep fixed proportions:

| Group | Share | Transmitter | Role |
| --- | --- | --- | --- |
| sensory | 12% | excitatory | receives external drive |
| local | 63% | excitatory | recurrent processing |
| inhibitory | 25% | inhibitory | feedback inhibition |

At 100 neurons that is 12/63/25, matching the phase-1 demo. At 1,000 it is
120/630/250; at 10,000 it is 1,200/6,300/2,500.

Seven projections are wired probabilistically:

```text
sensory -> local
sensory -> inhibitory
local   -> local
local   -> sensory (feedback)
local   -> inhibitory
inhibitory -> local
inhibitory -> inhibitory
```

Weights, jitter, and delay ranges are the phase-1 values. Connection
probabilities are multiplied by `min(1, 100 / N)` so the expected in-degree
stays close to the 100-neuron reference instead of growing with `N`. This is an
engineering choice for comparable dynamics across scales, not a biological
claim. It also keeps the 10,000-neuron circuit at about 212k synapses rather
than a dense 10k network.

### 17.2 Drive, not behaviour

`Circuit::drive` adds three kinds of input immediately before `Network::step`:

- tonic currents on sensory, local, and inhibitory groups;
- Poisson receptor pulses on sensory neurons (40 Hz baseline, 100 Hz during the
  stimulus window), added with `add_input_pulse`;
- a low-rate ambient pulse stream to random local neurons.

The stimulus is a current window, not a motor command. The network decides
whether and when to spike. No weights, voltages, or spike counts are overridden
by the demo.

### 17.3 Read-only monitoring

`monitoring` derives everything from the network without mutation:

- `group_snapshots` — spikes, mean rate, active neurons, mean voltage, and mean
  outgoing weight per group;
- `connectivity_summary` — group-to-group synapse counts and E/I totals;
- `weight_summary` — min/max/mean weight, split by transmitter type;
- `ActivityTrace` — per-group spike counts in fixed time bins.

The terminal demo and the stability binary both use these functions. A future
dashboard can consume the same data without changing the simulation.

### 17.4 Scaling assumptions

- Timestep, neuron parameters, weight ranges, delays, and STDP parameters are
  held constant across sizes.
- Group proportions are held constant.
- Expected in-degree is held roughly constant by scaling probabilities.
- Background drive draws scale with the local population so the per-neuron
  event rate does not grow with `N`.
- Random wiring uses a per-circuit seed, so a seed reproduces the exact circuit.

These assumptions make cross-scale comparisons possible. They are not a claim
that biological brains preserve in-degree.

## 18. Phase 2 validation and the homeostasis decision

The stability binary runs fresh circuits for each seed and checks:

| Check | Criterion |
| --- | --- |
| Mean rate | 0.10–40 Hz |
| Last-quarter rate | 0.10–40 Hz |
| Any group rate | ≤ 80 Hz |
| Active fraction | ≥ 10% |
| Mean weight drift | within ±50% of initial |

The last-quarter check catches a circuit that averaged a healthy rate but went
silent or hyperactive near the end of the run.

Measured results are in [BENCHMARKS.md](BENCHMARKS.md). In summary:

- 1,000 neurons: 10/10 seeds pass at 60 s; 5/5 pass at 300 s.
- 10,000 neurons: 3/3 pass at 60 s and 3/3 at 180 s.
- Plasticity-off control: 3/3 pass with zero weight drift.
- Mean firing rate stays around 10–12 Hz overall, sensory around 32 Hz, local
  around 8 Hz, inhibitory around 6–9 Hz; the last-quarter rate stays in the same
  range, so the circuit does not die late in a run.
- Mean weight drift is about +2.4% after 60 s and +5.5% after 300 s at 1,000
  neurons; about +4.5% after 180 s at 10,000 neurons.

**Decision:** homeostatic scaling is *not* required for phase 2. The circuit is
active, bounded, and stable over the tested scales and durations without it.
The drift is slow but not proven to stop, so the decision is deliberately
provisional: phase 4/8 should re-measure over hours and add a homeostatic
mechanism if drift approaches a bound or activity loses its stimulus response.
Soft STDP bounds and E/I balance are enough at present.

## 19. Phase 3 organism

### 19.1 Scope and the honesty rule

Phase 3 adds a body, receptors, and a closed loop. The rule is simple: **the body
integrates only a drive decoded from motor-neuron spikes**. There is no scripted
path, no `walk_to_light()` call, and no direct sensor-to-body shortcut.

The phase-3 scope is ground locomotion: forward speed and turning. Flying,
altitude, take-off/landing, collision, and real vision or olfaction remain TODO
for later phases. Feeding and rest arrive in phase 4; they modulate inputs rather
than overriding the motor loop.

### 19.2 Nine-group network

`organism::build_organism` builds one network at 100, 1,000, or 10,000 neurons
with fixed shares:

| Group | Share | Transmitter | Role |
| --- | --- | --- | --- |
| `vision_left` | 6% | excitatory | left-eye receptor pool |
| `vision_right` | 6% | excitatory | right-eye receptor pool |
| `odour` | 4% | excitatory | odour receptor pool |
| `touch` | 4% | excitatory | touch receptor pool |
| `local` | remainder | excitatory | recurrent processing |
| `inhibitory` | 20% | inhibitory | feedback inhibition |
| `motor_forward` | 4% | excitatory | forward motor pool |
| `motor_left` | 4% | excitatory | left-turn motor pool |
| `motor_right` | 4% | excitatory | right-turn motor pool |

At 100 neurons the groups are 6 / 6 / 4 / 4 / 48 / 20 / 4 / 4 / 4; at 1,000 they
are 60 / 60 / 40 / 40 / 480 / 200 / 40 / 40 / 40; at 10,000 they are
600 / 600 / 400 / 400 / 4,800 / 2,000 / 400 / 400 / 400. The remainder goes to
`local`, so every neuron is covered exactly.

Projection probabilities are multiplied by `min(1, 100 / N)`, as in phase 2, so
the expected in-degree stays comparable across scales. Receptor pools project to
local and inhibitory populations. Local recurrent excitation and feedback
inhibition use the phase-2 weights. Motor pools receive recurrent local input and
direct receptor input.

Vision is wired laterally:

```text
vision_left  -> motor_forward, motor_left  (stronger), motor_right (weak)
vision_right -> motor_forward, motor_right (stronger), motor_left  (weak)
odour        -> motor_forward
touch        -> motor_forward
```

A light on the body's left therefore excites the left-turn pool more than the
right one, and the body turns toward the light. This is a hand-designed
reflex-like pathway, not learning. At 1,000 neurons the left-vision to left-motor
projection has about 75 synapses and to right-motor about 11; the right-vision
projections mirror it (about 85 vs 15).

### 19.3 Receptor encoding

`senses::SensorFrame` holds four normalised intensities. `receptor_currents`
maps them to one-step currents:

```text
I_vision = tonic + vision_gain * intensity
I_odour  = tonic + odour_gain  * concentration
I_touch  = tonic + touch_gain  * contact
```

Everything is clamped to `[0, 1]` first, so a bad or non-finite sensor value
cannot inject an absurd current. Tonic current is present even in darkness or
silence.

The phase-3 `SensoryScene` is a placeholder:

- a point light at `(250, 180)`, attenuated as `1 / (1 + d / 400)`;
- an odour source at `(-200, 220)`, decaying as `exp(-d / 250)`;
- a vertical touch surface at `x = 400` with an 80-unit range;
- two eyes offset by ±0.45 rad from the heading with a Gaussian angular response
  of width 0.55 rad.

`sample_scene` turns body pose into a frame. This is receptor encoding, not
perception: there is no image, no odour field, no object recognition, and no
texture. Phase 6 replaced this placeholder with a real world; section 22 documents
the replacement.

### 19.4 Drive, not behaviour

`Organism::step` runs this order:

1. sample the scene at the current body pose,
2. inject receptor currents into the four receptor pools,
3. add tonic currents to local, inhibitory, and motor pools,
4. add a low-rate ambient pulse stream to random local neurons,
5. step the spiking network,
6. filter this step's motor spikes into per-pool rates,
7. decode forward and turn drive,
8. integrate the body with `dt`.

Tonic currents are set slightly above rheobase for the local population (16 mV)
so it keeps a low, self-sustaining rate; inhibition shapes it. Motor pools get
3 mV, below rheobase, so they fire mainly when local activity drives them. The
ambient stream (40 Hz of draws, 60 mV pulses) adds irregularity. These are
simulation parameters chosen for a stable, moving organism, not measurements
from *Drosophila*.

### 19.5 Motor readout

Each motor pool's rate is an exponential mean of its spikes:

```text
rate <- rate * exp(-dt / tau)  +  spikes_in_pool * 1000 / (tau * pool_size)
```

Dividing by pool size makes the same thresholds work at every circuit size.
`decode_motor` subtracts a forward threshold (1 Hz) and a turn threshold (0.5 Hz):

```text
forward = max(forward_rate - forward_threshold, 0)
turn    = max(left_rate - turn_threshold, 0)
        - max(right_rate - turn_threshold, 0)
```

Positive turn is counter-clockwise (left). The filter time constant is 100 ms.

### 19.6 Body physics

The body is a point mass with heading:

```text
dv/dt    = thrust_gain * forward - linear_drag * v
domega/dt = turn_gain * turn - turn_drag * omega
dheading/dt = omega
dx/dt    = v * cos(heading)
dy/dt    = v * sin(heading)
```

Speed is clamped to `[0, max_speed]`; turn rate is clamped to
`±max_turn_rate`; heading is wrapped to `[-pi, pi)`. Defaults: `thrust_gain = 1`,
`linear_drag = 0.6`, `turn_gain = 2`, `turn_drag = 4`, `max_speed = 40`,
`max_turn_rate = 3`.

The body has no collision geometry, friction anisotropy, articulated legs, or
aerodynamics. Those are later-phase work.

### 19.7 Measured behaviour

At 1,000 neurons, 20 s, seed 42, STDP on:

- the fly leaves the origin, turns toward the light as left-eye input rises, and
  reverses the turn when the light crosses to the right eye;
- it reaches the light neighbourhood around 14 s and then circles it;
- motor means are roughly forward 17 Hz, left 16 Hz, right 13 Hz; group rates are
  local ~16 Hz, inhibitory ~14 Hz;
- path length is about 490 world units, net displacement about 280;
- 160k–185k steps/s (about 40–46× real time) and 0.67 MiB.

At 100 neurons it reaches the light too, at 857k steps/s (214× real time) and
0.07 MiB. At 10,000 neurons it also homes on the light, at about 15k steps/s
(3.7× real time) and 8.24 MiB. A 300 s run at 1,000 neurons stays active and near
the light (local ~16.5 Hz, inhibitory ~15.5 Hz, motor ~20–24 Hz) without silence
or runaway; mean weight drift is about +9% after 300 s. The same 20 s walk works
with `--no-plasticity`, so the basic sensorimotor loop does not depend on
learning.

### 19.8 Phase-3 limitations

- Ground locomotion only: no flight, altitude, take-off, or landing.
- The scene is a placeholder; there is no world, food, obstacle, or collision.
- Vision is a two-channel intensity/asymmetry signal, not an image.
- Odour is a single concentration, not a field or plume.
- Touch is a proximity surface, not contact mechanics.
- The lateralised visual pathway is hand-wired, not learned.
- The motor readout averages pool rates; it has no muscle recruitment or
  left/right gait dynamics.
- The body is a point mass with drag, not articulated biomechanics.
- No hunger, energy, rest, reward, or memory in phase 3. Hunger, energy, feeding,
  and rest are added in phase 4; reward and memory remain phase 5.

## 20. Phase 4 survival

### 20.1 Scope and the honesty rule

Phase 4 adds slow physiological state: hunger, energy, gut contents, feeding,
rest, and metabolism. The rule is the same as in phase 3: **survival state
changes the input side of the brain, not the motor command**. It scales receptor
gain and tonic/ambient drive. It never writes a motor rate, a body velocity, or a
scripted feeding action.

The fly feeds only by contacting the placeholder food patch. Nothing decides
"the fly should eat now"; contact plus a bite rate determines ingestion. Phase 6
replaces the patch with distributed world sources but keeps the same contact rule.

### 20.2 State and update

Hunger rises with time and activity:

```text
hunger <- clamp(hunger + (hunger_rate + activity * activity_hunger_rate) * dt)
```

While awake, energy drains at a baseline plus an activity-dependent term; while
resting, it recovers:

```text
awake:   energy <- clamp(energy - (drain + activity * activity_drain) * dt)
resting: energy <- clamp(energy + rest_recovery * dt)
```

Food in the gut is processed independently of the current movement:

```text
processed <- min(gut, metabolism_rate * dt)
gut       <- gut - processed
energy    <- clamp(energy + processed * energy_per_food_unit)
```

Ingestion adds to the gut and relieves hunger immediately:

```text
accepted <- min(food_units, max_gut - gut)
gut      <- gut + accepted
hunger   <- clamp(hunger - hunger_relief * accepted)
```

Rest uses hysteresis so it cannot chatter at one threshold: energy at or below
`rest_enter_energy` enters rest, and energy at or above `rest_exit_energy` leaves
it. Activity is `0.75 * speed / max_speed + 0.25 * |turn_rate| / max_turn_rate`,
clamped to `[0, 1]`.

### 20.3 Modulation, not motor control

Survival state produces four gains:

```text
vision_gain     = low_energy_vision_gain + (1 - low_energy_vision_gain) * energy
odour_gain      = 1 + hunger_odour_gain * hunger
touch_gain      = 1
energy_factor   = energy_background_floor + (1 - energy_background_floor) * energy
background_gain = (1 + hunger_background_gain * hunger) * energy_factor
                  * (resting ? rest_background_gain : 1)
```

`vision_gain`, `odour_gain`, and `touch_gain` multiply the sampled sensor frame
before receptor currents are computed, then the frame is clamped to `[0, 1]`.
`background_gain` multiplies the local/inhibitory/motor tonic currents and the
ambient pulse amplitude. A hungry fly is more odour-sensitive; a tired fly has
dimmer vision and weaker spontaneous drive; a resting fly has much weaker
background drive.

This is deliberately one-way. The brain still receives spikes, decides what to
spike, and drives the body through the normal motor readout. Phase 4 does not add
a `feed()` motor pool or a direct rest clamp.

### 20.4 Food patch

`FoodPatch` is a single circular source with a position, amount, contact radius,
and bite rate. On each step, if the body is inside the radius and food remains,
the organism offers `min(bite_rate * dt, amount)` to `SurvivalState` and removes
only what the gut accepts. The patch depletes and does not regrow in phase 4.

This is intentionally smaller than phase 6. Phase 6 replaced it with distributed,
depleting, regrowing sources and collision-aware movement.

### 20.5 Step order

`Organism::step` now runs:

1. derive survival modulation from the current state,
2. sample the scene at the body pose,
3. apply survival gain to the sensor frame,
4. inject receptor currents,
5. add gain-scaled tonic and ambient drive,
6. step the spiking network,
7. filter motor spikes and decode forward/turn drive,
8. integrate the body,
9. consume food if in contact,
10. update hunger, energy, gut, and rest from this step's activity.

The ordering keeps the loop causal: state from the previous step modulates this
step's input, and this step's movement affects the next state update.

### 20.6 Measured behaviour

Representative runs at 1,000 neurons, seed 42:

- **20 s, default patch at the odour source:** hunger rises 0.35 → 0.62, energy
  falls 0.90 → 0.71, no food is reached, path about 500 units, ~170k steps/s
  (42× real time).
- **60 s, `--food-at-light`:** the fly reaches and circles the light, eats about
  10.35 of 12 food units, hunger falls to 0, energy recovers to 1.0 through
  digestion and rest-free recovery.
- **180 s, `--no-food`:** hunger reaches 1.0, energy falls to the rest threshold,
  the fly rests for about 24 s total, and it ends awake at energy 0.58 with hunger
  still saturated.

These are single-seed demo measurements, not population statistics.

### 20.7 Phase-4 limitations

- One placeholder patch, no distributed or regrowing food.
- One nutrient type; no water, toxins, or food quality.
- Rest is a binary homeostatic state, not sleep staging or circadian rhythm.
- Hunger and energy are scalar and identical across individuals.
- Feeding has no mouth, proboscis, or ingestion biomechanics.
- No feeding motor pool or learned food-seeking; odour still only modulates
  forward drive.
- Reward learning and food memory are added in phase 5.
- Survival state is not saved yet; persistence is phase 7.
- The timescales are chosen for a watchable demo, not measured fly metabolism.

## 21. Phase 5 learning and memory

### 21.1 Scope and the honesty rule

Phase 5 adds a reduced reward signal and a reduced spatial memory. The rule is:

- reward changes **plasticity**, not the motor command;
- memory changes **visual receptor input**, not the motor command;
- the network still decides what to spike, and the body still moves only from
  decoded motor spikes.

There is no reward-seeking script, no `walk_to_food()`, no value function, no
dopamine model, no replay buffer, and no LLM. The implementation is intentionally
small enough to test and to explain.

### 21.2 Reward-modulated STDP

`RewardConfig` lives in `brain::learning`. `Network` owns one `reward_trace` and
decays it every step:

```text
trace <- clamp(trace * exp(-dt / tau_reward), 0, max_trace)
```

`apply_reward(amount)` raises the trace; non-finite or non-positive amounts are
ignored, and the trace is clamped to `max_trace`. The organism calls it for:

```text
food:  food_reward_per_unit * accepted_food_units
rest:  rest_reward_per_s * dt
```

During STDP, excitatory updates use

```text
LTP delta <- delta * (1 + ltp_gain * trace)
LTD delta <- delta * (1 + ltd_gain * trace)
```

Inhibitory updates are unchanged. The soft bounds still apply after scaling, so
the weight stays in `[0, w_max]`. `LearningStats::rewarded_updates` counts
excitatory updates made while the trace was positive, which makes the effect
observable without claiming that each update was "the" rewarded one.

This is a three-factor rule in the reduced sense: the pre/post pair supplies
timing, and the scalar trace supplies a global neuromodulatory gate. It is not a
synaptic eligibility trace and it cannot assign credit to one pathway in
isolation.

### 21.3 Spatial memory

`memory::SpatialMemoryState` stores one `position` and one `strength`. Feeding
calls `remember(food_position)`:

```text
first encoding: position <- food, strength <- max(initial_strength, learning_rate)
later encoding: position <- (1 - a) * position + a * food
                strength <- min(strength + learning_rate, max_strength)
```

with `a = learning_rate` clamped to `[0, 1]`. The estimate therefore moves
toward repeated sightings instead of jumping to the latest one.

Maintenance is a scalar rule:

```text
awake: strength <- clamp(strength - awake_decay_per_s * dt, 0, max_strength)
rest:  strength <- clamp(strength + sleep_consolidation_per_s * dt, 0, max_strength)
```

Sleep consolidates only an existing memory. If strength is zero, it stays zero;
sleep cannot invent a memory at the origin. This was a real bug caught by a
180 s no-food run before the fix, and the test
`memory_fades_completely_and_can_be_forgotten` pins the corrected behaviour.

Recall converts the remembered bearing into two visual currents:

```text
bearing  = atan2(remembered_y - y, remembered_x - x)
relative = wrap(bearing - heading)
gain     = recall_gain_mv * strength
I_left   = gain * exp(-(wrap(relative - eye_offset))^2 / (2 * spread^2))
I_right  = gain * exp(-(wrap(relative + eye_offset))^2 / (2 * spread^2))
```

The currents are added to the left and right visual receptor pools after the
scene currents. The network is free to ignore them; memory does not set a motor
rate or a body velocity. With the default 50 mV gain at full strength, a
straight-ahead memory injects about 43 mV into each pool, enough to make the
visual neurons spike at 1,000 neurons. The value is a tuning choice, not a
biological measurement.

### 21.4 Organism step order

`Organism::step` now runs:

1. derive survival modulation from the current state,
2. sample the scene at the body pose,
3. apply survival gain to the sensor frame,
4. inject scene receptor currents,
5. add remembered-food currents to the visual pools,
6. add gain-scaled tonic and ambient drive,
7. step the spiking network (which also decays the reward trace and applies
   reward-scaled STDP),
8. filter motor spikes and decode forward/turn drive,
9. integrate the body,
10. consume food if in contact; a meal raises reward and encodes memory,
11. update hunger, energy, gut, and rest,
12. add the rest reward if resting,
13. decay or consolidate memory according to the rest state.

The order keeps every phase input-side. The only new coupling to movement is
indirect: a meal requires contact, and contact requires the network to have
driven the body there.

### 21.5 Odour-conditioning demo

`fly-conditioning` builds two organisms from the same seed and wiring. Both get
the same pairing:

```text
odour pulse (train_steps) -> forward-motor burst (train_steps)
```

Only the rewarded run receives `apply_reward(1.0)` at the forward burst. The
reward trace is 20 ms in this demo so it gates that burst and has decayed before
the next trial. Before and after every trial, a probe measures the mean forward
rate during odour-only stimulation with learning disabled.

This is a reduced paradigm: it tests whether reward changes the odour → forward
pathway, not whether the fly understands food. The probe is noisy because the
direct projection is only 40 synapses at 1,000 neurons; the direct weight is
reported as the stronger measurement.

Representative output (1,000 neurons, 8 trials, seed 42):

| Metric | Rewarded | Control |
| --- | --- | --- |
| Initial odour response | 6.421 Hz | 6.421 Hz |
| Final odour response | 103.981 Hz | 100.182 Hz |
| Direct odour → forward weight | 13.159 mV | 11.768 mV |
| Rewarded updates | 18,731 | 0 |

Both runs adapt across trials through ordinary STDP; the rewarded run is
consistently a little ahead in the late trials and its direct pathway is about
12% stronger.

### 21.6 Measured behaviour

Representative 1,000-neuron, seed 42 `fly-organism` runs:

| Run | Result |
| --- | --- |
| 20 s, default | no food reached, reward trace 0, memory none, 137k steps/s (34× real time) |
| 60 s, `--food-at-light` | 12.03 units eaten, memory `(250, 180)` strength 0.93, recall L 13.23 / R 1.18 mV, 19.2M rewarded updates, 143k steps/s (36×) |
| 180 s, `--no-food` | rest 24 s, no phantom memory after the fix, 12.1M rewarded updates (rest), 148k steps/s (37×) |
| 60 s, `--food-at-light --no-reward` | 11.73 units eaten, reward trace 0, 0 rewarded updates, memory still forms (strength 0.99) |
| 60 s, `--food-at-light --no-memory` | 10.70 units eaten, reward trace 0.407, 16.2M rewarded updates, memory none |

The large rewarded-update counts come from the default 1,000 ms reward trace:
once food is found, the trace stays positive across many steps, so many
excitatory updates are counted as rewarded. That is expected for a global gate,
and it is one reason the conditioning demo uses a short trace.

### 21.7 Phase-5 limitations

- One global reward scalar; no pathway-specific credit assignment.
- Reward is raised by food and rest only; no pain, water, or social signals.
- Spatial memory holds one food position and one strength; no map, multiple
  sites, odour identity, route, or episode.
- Recall is a visual current; it cannot drive a turn without the visual pathway.
- Sleep consolidation is a scalar maintenance rule, not sleep staging or replay.
- The conditioning probe is noisy and the direct pathway is sparse. Tests and the
  pathway-weight report carry the stronger evidence.
- Reward, memory, and their traces are not saved yet; persistence is phase 7.
- The timescales and gains are demo tuning choices, not measurements from
  *Drosophila*.

## 22. Phase 6 world

### 22.1 Scope and the honesty rule

Phase 6 replaces the placeholder scene with a world the organism owns. The rule
is unchanged: **the world supplies receptor input, never a motor command**. Light,
odour, and touch are sampled at the body pose; the network decides what to spike;
the body still integrates only decoded motor activity.

The world is a reduced 2D environment, not a physical simulation. It has no
fluid dynamics, odour plume, texture, image, articulated geometry, or soft-body
contact. Collision is positional correction with damping. Food is a scalar amount
per source. These choices keep the environment testable and deterministic.

### 22.2 Geometry and entities

`WorldConfig` is static description stored in `OrganismConfig`; `World` is the
live state stored in `Organism`. The world owns:

| Entity | Fields | Role |
| --- | --- | --- |
| `Bounds` | min/max x and y | rectangular limits and wall touch |
| `LightSource` | position, intensity | visual stimulus |
| `FoodSource` | position, amount, capacity, radius, bite rate, regrowth, odour | food and odour |
| `Obstacle` | `Circle` or `Rect` | solid movement, light, and odour blocker |
| `Surface` | endpoints, touch range | non-solid tactile segment |

Validation rejects non-finite values, empty bounds, negative sizes, food above
capacity, a body radius larger than the world, and non-positive attenuation
scales. `WorldConfig::empty()` builds a huge empty world with no lights, food,
obstacles, or surfaces; the conditioning demo uses it to isolate injected input.

The default world has bounds `[-600, 600] × [-450, 450]`, body radius 8, two
lights at `(250, 180)` intensity 1.0 and `(-350, -250)` intensity 0.55, three food
sources at `(-200, 220)`, `(330, -120)`, and `(-400, -300)` with capacities
8 / 6 / 6, a rectangular obstacle at `(0, -260)` with half extents `220 × 18`, a
circular obstacle at `(140, 40)` radius 35, and a vertical surface at
`x = 450` from `y = -200` to `y = 200` with range 30. `light_scale = 400`,
`odour_scale = 250`, and `touch_range = 40`.

### 22.3 Sensory sampling

`World::sample(position, heading)` returns a clamped `SensorFrame`. Vision sums
every light source:

```text
d          = hypot(light - position)
relative   = wrap(atan2(dy, dx) - heading)
attenuation = 1 / (1 + d / light_scale)
visible    = 1 if the segment is clear, else 0
I_eye      = sum(intensity * attenuation * visible * eye_response(relative, ±0.45))
eye_response(angle, offset) = exp(-(wrap(angle - offset))^2 / (2 * 0.55^2))
```

Left and right eyes use opposite offsets, so a light on one side makes that eye
brighter. `line_of_sight` tests every obstacle with a circle-to-segment distance
or a slab test for rectangles. An observer already inside an obstacle ignores
that obstacle, so an impossible pose cannot black out the world.

Odour sums food sources:

```text
fraction   = clamp(amount / capacity, 0, 1)
attenuation = exp(-d / odour_scale)
visible    = 1 if clear, else 0.10
odour      = sum(odour_intensity * fraction * attenuation * visible)
```

A wall therefore reduces odour without making it zero, and an exhausted source
stops contributing. This is a scalar field approximation, not diffusion.

Touch is the maximum proximity over bounds, obstacles, and surfaces:

```text
proximity(d, range) = clamp(1 - d / range, 0, 1)   (0 when range <= 0)
```

`Bounds::distance_to_edge`, `Obstacle::distance_to` (zero inside), and
`Surface::distance_to` supply the distances. Touch does not carry direction or
identity.

### 22.4 Collision and body motion

After the body integrates its decoded drive, `World::resolve` corrects the pose:

1. clamp the point inside the bounds with a `body_radius` margin;
2. push it out of every obstacle by `body_radius`;
3. clamp to the bounds again.

`resolve` returns `Some(position)` only when the point moved. The organism applies
the correction and multiplies speed by 0.25 and turn rate by 0.5. It never edits
heading or writes a motor rate, so the brain must drive the body away from the
obstacle. A point deep inside a rectangle is pushed out through the nearest face;
a point exactly at a circle centre is pushed along `+x`.

### 22.5 Food, depletion, and regrowth

`World::feed_at(position, dt, accept)` gives every source within its contact
radius a chance to feed:

```text
offered  = min(bite_rate * dt, amount)
accepted = clamp(accept(offered), 0, offered)
amount  <- amount - accepted
```

The closure is `SurvivalState::feed`, so the gut capacity still caps intake across
sources. Only accepted food leaves the world. The source that supplied the most
food is reported with its position, and the organism uses it to encode spatial
memory. `World::step` regrows each source by `regrowth_per_s * dt` toward
`max_amount` and advances world time. `--no-food` / `--food 0` removes the sources
entirely, so regrowth cannot reintroduce food.

### 22.6 Ownership and snapshots

`OrganismConfig` contains `WorldConfig`; because food and geometry are `Vec`s, the
config is `Clone` but no longer `Copy`. `build_organism` clones the config into a
live `World`. `WorldSnapshot` holds elapsed time and per-source food amounts;
`restore` validates the source count, time, and every amount against capacity.
This is in-memory ownership only: writing the snapshot to disk is phase 7.

### 22.7 Organism step order

`Organism::step` now runs:

1. derive survival modulation from the current state,
2. sample the world at the body pose,
3. apply survival gain to the sensor frame,
4. inject receptor currents,
5. add remembered-food currents to the visual pools,
6. add gain-scaled tonic and ambient drive,
7. step the spiking network (reward-trace decay and reward-scaled STDP),
8. filter motor spikes and decode forward/turn drive,
9. integrate the body,
10. resolve collision against bounds and obstacles,
11. consume food from every source in contact; a meal raises reward and encodes
    the best source position,
12. advance food regrowth and world time,
13. update hunger, energy, gut, and rest,
14. add the rest reward if resting,
15. decay or consolidate memory according to the rest state.

Movement still comes only from step 8 → 9. Collision changes position and damps
velocity after the fact; feeding requires the body to have reached a source under
network control.

### 22.8 Measured behaviour

Representative 1,000-neuron, seed 42 `fly-organism` runs:

| Run | Result |
| --- | --- |
| 20 s, default | no food eaten, 115k–177k steps/s (29–44× real time) |
| 60 s, default | no food eaten, 14.98 of 20 capacity left after regrowth, 150k–179k steps/s (38–45×) |
| 60 s, `--food-at-light` | 14.67 units eaten, memory `(246, 173)` strength 1.00, 27.8M rewarded updates, 78k–146k steps/s (20–37×) |
| 60 s, `--food-at-light --no-reward` | 14.71 units eaten, reward trace 0.000, 0 rewarded updates, memory still forms at strength 1.00, recall L 8.32 / R 0.52 mV |
| 60 s, `--no-food` | no sources, 0 units eaten, energy 0.34, rest 0 s, 108k–183k steps/s (27–46×) |
| 180 s, `--no-food` | rest 24.0 s, energy 0.55, no phantom memory, 145k–186k steps/s (36–47×) |

The `--food-at-light` cluster sits in a ring of radius 8 around the first light,
which is why the remembered position is near but not exactly the light. The
updated zero-reward report now counts only reward the network actually applied, so
disabling reward shows `last reward 0.0000` while memory still forms. Throughput
varies by tens of percent between sessions on the reference machine, so the ranges
are representative rather than precise.

### 22.9 Phase-6 limitations

- 2D plane only; no flight, altitude, articulated body, or 3D world.
- Light is a point source with binary occlusion and a simple distance falloff.
- Odour is a scalar per source with fixed wall leakage; no wind, diffusion, or
  plume.
- Touch is a proximity scalar with no direction, texture, or contact force.
- Collision is positional correction plus speed damping, not impulse physics.
- Food is one scalar amount, one nutrient, and one bite rate per source.
- Surfaces can be felt but not landed on, climbed, or gripped.
- The world is not persisted to disk; the snapshot is in memory only.
- There is no renderer, camera, sprite, or desktop overlay.
- Default geometry, gains, and scales are demo tuning choices, not measurements
  from a real environment.

## 23. Phase 7 persistence and desktop integration

### 23.1 Two boundaries

Phase 7 adds two things that must not leak into the simulation:

1. **Persistence** — `src/save.rs`, ordinary library code inside
   `#![forbid(unsafe_code)]`.
2. **Desktop presentation** — `src/bin/desktop/`, a separate binary that owns all
   Win32 FFI.

The dependency direction is one-way: the binary depends on the library; the
library never depends on the binary, the window, or the filesystem beyond an
explicitly passed path. This keeps the neural engine headless, testable, and
platform-free.

### 23.2 Snapshot and restore

To persist a running simulation, the private state of the network, memory, motor
filter, and RNG must be readable without exposing mutable internals. Phase 7 adds
narrow snapshot/restore APIs:

| Type | New API |
| --- | --- |
| `Network` | `NetworkSnapshot`, `snapshot()`, `restore()` |
| `SpatialMemoryState` | `SpatialMemorySnapshot`, `snapshot()`, `restore()` |
| `Rng` | `state()`, `from_state()` |
| `MotorReadout` | `raw_rates()`, `restore_rates()` (crate-private) |
| `Organism` | `background_draws()`, `restore_background_draws()` (crate-private) |

`Network::restore` validates the timestep, delay window, group layout, synapse
count and per-synapse topology, array lengths, finiteness, ranges, and learning
config before replacing state, then marks the CSR tables dirty and rebuilds them.
A restore that does not match the rebuilt network fails instead of producing a
subtly wrong brain.

### 23.3 Save format

The file layout is deliberately small and dependency-free:

```text
magic "DFLY" (4 bytes)
version u16
payload length u64
FNV-1a checksum u32 (over the payload)
payload bytes
```

The payload is a little-endian, length-prefixed binary encoding of:

- `OrganismConfig` (neurons, seed, timestep, plasticity flag, body, senses,
  motor, drive, survival, reward, memory, and the full `WorldConfig`);
- `NetworkSnapshot` (groups, packed synapses with weights, membrane and synaptic
  state, refractory timers, spike times/counts, STDP traces, delay ring, learning
  config and stats, reward trace, last spikes, time, step count);
- body pose and distance; world snapshot (time and per-source food amounts);
- survival state; memory snapshot; motor filter state; RNG state; ambient draw
  count; and the most recent frame, rates, drive, currents, collision flag,
  modulation, recall, consumed food, and applied reward.

Loading rebuilds the organism from the saved configuration, restores the network
and every dynamic component, and rejects trailing or short payloads. A malformed
length, invalid boolean, bad enum tag, non-finite value, or out-of-range state is
an error, not a silent clamp.

### 23.4 Atomicity and corruption resistance

`save_organism` writes the new bytes to `<path>.tmp` and flushes them, moves the
existing file to `<path>.bak`, and renames the temporary file into place. If the
final rename fails, the backup is restored so the previous save survives.
`load_organism` tries the main file first and falls back to `<path>.bak` when the
main file is missing, truncated, corrupt, checksum-mismatched, or from an unknown
version. Unknown versions are rejected, never guessed at.

FNV-1a is used as a fast integrity check against corruption, not as a security
primitive.

### 23.5 Desktop overlay

`fly-desktop` is the only target with `unsafe` code. It hand-writes the small
subset of Win32 it needs (`win32.rs`) instead of pulling in a dependency:

- `RegisterClassExW` / `CreateWindowExW` for a `WS_POPUP` window with
  `WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` (plus `WS_EX_TRANSPARENT`
  for click-through);
- a 32-bit top-down DIB and `UpdateLayeredWindow` with `ULW_ALPHA` for per-pixel
  alpha;
- `RegisterHotKey` for global controls;
- `SystemParametersInfoW(SPI_GETWORKAREA)` to map world coordinates into the
  primary work area with a margin;
- `RegOpenKeyExW` / `RegSetValueExW` / `RegDeleteValueW` for the optional startup
  entry.

**Z-order strategy.** The overlay first tries to parent itself to the `WorkerW`
window behind the desktop icons (the `Progman` `0x052C` trick plus an
`EnumWindows` search). When that succeeds it behaves like part of the wallpaper.
When WorkerW is unavailable it instead becomes a topmost, non-activating popup.
Each frame it checks whether its parent still exists; if Explorer restarted and
the parent vanished, it detaches and drops back to topmost. The overlay never
touches Explorer's window ordering directly.

**Rendering.** `render.rs` is a tiny software rasteriser. It draws anti-aliased
ellipses for shadow, wings, legs, abdomen with stripes, thorax, head, eyes,
antennae, and an optional pause badge into premultiplied BGRA, then
`UpdateLayeredWindow` composites it. There are no image assets. The wing spread
and alpha follow speed and a time-driven flap phase; energy desaturates the body.

**Food markers.** The overlay also draws one marker per food source so the food
is not invisible. A source within 220 world units of the fly is drawn at its
relative offset as a small green tuft; a farther source is pinned to a circular
rim about five pixels inside the overlay edge as a dot pointing toward it. The
local view radius maps to that rim, and screen y is flipped. Marker strength
fades with distance (floor 0.28), and canopy or dot alpha also falls as the
source is depleted. Markers are drawn before the fly so the fly passes in
front. They are presentation only: `food_markers` reads world state, never
writes it, and the fly still has to sense and reach food through its own odour
and touch receptors. There is still no full-screen world view; the window
follows the fly and shows only the local neighborhood and rim directions.

**Loop decoupling.** The window loop pumps messages, advances the simulation by
the elapsed wall time with a per-frame step cap, renders, and sleeps to hold the
target FPS. Rendering is therefore slack: a slow frame drops wall-clock progress
but cannot make the brain run unbounded.

### 23.6 Controls and startup

Global hotkeys: `Ctrl+Alt+P` pause/resume, `Ctrl+Alt+H` hide/show,
`Ctrl+Alt+C` toggle click-through, `Ctrl+Alt+S` save now, `Ctrl+Alt+Q` quit and
save. `--install-startup` writes
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\DesktopFly` pointing at the
current executable; `--remove-startup` deletes it. The default save is
`%APPDATA%\DesktopFly\fly.dfly`, autosave is 60 s, the default organism is 1,000
neurons, and rendering targets 60 FPS.

### 23.7 Phase-7 limitations

- The sprite is procedural, not an asset pipeline or animated wing physics.
- WorkerW parenting is undocumented and may differ across Windows builds; the
  topmost fallback is the guaranteed path.
- Placement uses the primary work area, without per-monitor DPI handling.
- Saves are whole snapshots with no schema migration; unknown versions are
  rejected.
- The checksum is integrity-only.
- There is no egui dashboard yet; the live terminal dashboard remains the
  inspector until phase 8.

## 24. Phase 8 profiling, instrumentation, and stabilization

Phase 8 adds measurement and one hot-loop rewrite. It does not change the neuron
model, the wiring, the step order, or the save format.

### 24.1 Full-application profiler

`fly-profile` (`src/bin/profile.rs`) is the measurement tool. It has two modes:

1. **Profile** — builds a seed-42 organism, warms it up, times whole
   `Organism::step` calls end to end, then replays the public step sequence with a
   timer around each stage, and finally measures save/load size and timing.
2. **Soak** — runs one organism per seed for a long simulated duration and checks
   invariants at a fixed step interval.

The timed replica covers survival modulation, world sampling, receptor
injection, memory recall, background drive, the network step, motor readout,
body integration, collision, feeding, food regrowth, survival update, and memory
update. The private rest reward is a scalar update and is not timed separately,
and the replica does not write the same cached output fields as `step`, so its
sum is an optimistic bound. The whole-step number is authoritative.

CPU speed on a loaded desktop drifts during a run, which makes one pass of the
replica unreliable. The profiler therefore repeats the phase pass (default 3,
`--phase-repeats`) and reports the fastest whole pass. Even so, absolute times
vary by more than 2× between windows on a busy machine.

### 24.2 Measured hot path and changes

The baseline profile showed the network step at 82% of the replica at 1,000
neurons and 97% at 10,000. With background drive included, the 10,000-neuron
shares settle at about 95% network, 3% background, and under 1% for world
sampling and every other stage. The network step was therefore the only useful
optimization target.

Changes in `src/brain/network.rs`:

- `integrate_neurons` takes per-group slices of `v`, `i_syn`, `i_ext`,
  `refractory_remaining`, `last_spike_time`, and `spike_count`, then zips them.
  This removes six indexed accesses (and their bounds checks) per neuron and
  makes the spike index `group start + offset` explicit.
- `decay_synaptic_currents` and `deliver_scheduled_currents` use slice loops
  instead of per-neuron indexing; the delay cursor wraps with a compare and
  reset instead of a modulo.
- `schedule_spikes` relies on the constructor check that
  `1 <= delay_steps <= max_delay_steps` and on a cursor in
  `0..max_delay_steps`, so the delay slot needs one conditional subtract instead
  of a modulo per synapse.
- `add_external_current_range` validates a range and a current once, then adds
  through a slice. Tonic drive, receptor pools, and memory recall use it in place
  of one checked call per neuron.

Every change preserves the arithmetic order per neuron and the same RNG calls,
so seeded runs are unchanged. The deterministic tests pass without edits.

The range API is the one change that did not move the measured needle:
background drive is dominated by its Poisson draws, and stayed at about 3.8 µs
per step at 10,000 neurons before and after. It was kept because it removes
thousands of redundant validations and reads more directly.

### 24.3 Desktop instrumentation

`fly-desktop --stats` (with `--stats-interval S`, default 10) makes the window
loop accumulate frames, simulation steps, render time, and frame time over each
window. Every interval it prints and appends to the log:

```text
stats: 60.0 fps | 4001 sim steps/s | 1.00x real time | render 0.31 ms | frame 0.93 ms | rss 8.73 MiB | network heap 0.67 MiB | sim 10.0 s
```

- FPS and steps/s are window averages, not instantaneous samples.
- The real-time factor is `steps_per_second × dt`.
- Render time is measured around `Overlay::render`; frame time includes the
  simulation and excludes the pacing sleep.
- Working set comes from `GetProcessMemoryInfo` in the desktop binary; the
  network heap is `Network::memory_bytes_estimate`.
- A final line is emitted at exit if at least one frame was rendered in the
  last window.

The flag is opt-in so an ordinary background run does not grow the log.

### 24.4 Soak invariants

`fly-profile --soak --seeds N --seconds S --check-every M` builds one organism
per seed and checks:

- body position, heading, speed, and turn rate are finite, and speed is
  non-negative;
- hunger and energy stay in `0..=1`, and gut stays in `0..=max_gut`;
- memory strength stays in `0..=max_strength` and its position is finite;
- every food source stays within `0..=capacity`;
- the reward trace is finite and non-negative, and network time is finite and
  non-negative;
- every membrane potential and synaptic current is finite, and presynaptic
  traces are finite and non-negative;
- the final mean weight is finite and within `0.1×..10×` of the initial mean.

A failure prints the seed, step, and reason, and the process exits nonzero. The
check copies a network snapshot (proportional to neurons plus synapses), so
multi-hour runs should raise `--check-every`.

### 24.5 Budgets and limitations

At 1,000 neurons the window loop holds 60 FPS and 1.00× real time with a 0.9 ms
frame and an 8.7 MiB working set; at 10,000 neurons it holds 60 FPS and 1.00×
with a 5.3–6.4 ms frame and 14.6 MiB. Real time needs 4,000 steps/s; measured
capacity is about 167k steps/s at 1k and 8.4k–13.5k at 10k, so simulation uses
roughly 2.5% of one core at 1k and 30–48% at 10k. The 1 GB budget is not close to
being reached.

The engine is still single-threaded. Given that headroom, Rayon and GPU work
would be speculative complexity, so they remain TODO. The egui dashboard also
remains TODO; the terminal dashboard and the statistics line cover inspection
for now.


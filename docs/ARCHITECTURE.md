# Architecture — Phases 1–5

This document explains what is implemented, why it is built this way, and where
the model stops being biological. It is the engineering companion to the code.

## 1. Scope

Phases 1–5 provide a headless spiking neural network, a reusable circuit, a
closed sensorimotor organism, slow survival physiology, and reduced learning and
memory:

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
- deterministic simulation, group-level inspection, and stability tooling.

It does **not** contain a full world, distributed food, obstacles, a renderer, a
Windows overlay, persistence, or a dashboard. Those arrive in later phases. The
neural engine, body, senses, survival layer, and memory form a standalone library
(`src/lib.rs`) with no platform code.

## 2. Layering

```text
binaries (main.rs, brain_bench.rs, stability.rs, organism.rs, conditioning.rs)
            │
            ▼
organism (senses → spiking network → motor readout → body)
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
survival (hunger, energy, feeding, rest, metabolism)
memory   (remembered food position, decay, consolidation, recall)
```

The dependency direction is one-way. `network` knows about neurons, synapses,
plasticity, learning, and the reward trace; `circuit`, `organism`, and `memory`
drive the network; `body`, `senses`, `survival`, and `memory` are small leaf
models; `monitoring` only reads the network. None of them know about rendering or
Windows.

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

`cargo test` runs 95 tests:

**Unit tests (76)** cover:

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
  memory-biased vision and turning, and reward-strengthened odour → forward
  weights,
- spatial memory encoding, saturation, awake decay, sleep preservation,
  lateralised recall, and the no-phantom-memory rule after sleep,
- group snapshots, connectivity matrix, weight summary, and activity traces,
- hunger and energy dynamics, rest hysteresis, digestion, gut capacity, feeding,
  survival modulation ranges, and food-patch validation.

**Binary tests (2)** cover the live path renderer: grid shape, start/end
markers, and optional scene bounds.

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

Current decisions (phases 1–5):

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
| World, distributed food, obstacles, real light/odour fields | Phase 6; phase 4 has one placeholder food patch and scene. |
| Overlay / click-through | Phase 7; Windows-specific code must stay outside the brain. |
| Saves | Phase 7; versioned format and atomic writes are needed. |
| Dashboard | Phase 7/8; terminal inspection is enough for now. |
| Sprites / animation | Phase 7; phase 3 reports body state as numbers and ASCII. |

## 14. How later phases connect

- **Sensory encoding (phase 3/6):** phase 3 converts placeholder visual,
  olfactory, and tactile estimates into receptor-group currents; phase 6 will
  replace the placeholder scene with a real world. Sensory information must not
  directly set motor state.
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
- **Persistence (phase 7):** serialize weights, traces, membrane state, time,
  group definitions, and RNG state with a versioned format and atomic replace.
- **Dashboard (phase 7/8):** read-only inspection that cannot stall the
  simulation. The network already exposes per-neuron voltage, spike counts,
  rates, degrees, weights, and learning counters.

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
texture. Phase 6 replaces this with a real world.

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
"the fly should eat now"; contact plus a bite rate determines ingestion.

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

This is intentionally smaller than phase 6. It gives feeding a physical trigger
and makes hunger/energy observable without pretending to be a world model.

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


# Architecture — Phase 2 neural engine

This document explains what is implemented, why it is built this way, and where
the model stops being biological. It is the engineering companion to the code.

## 1. Scope

Phases 1–2 provide a headless spiking neural network and a reusable circuit:

- leaky integrate-and-fire (LIF) neurons,
- delayed excitatory and inhibitory synapses,
- sparse structure-of-arrays (SoA) storage,
- pair-based STDP with soft bounds,
- a three-group circuit that scales from 100 to 10,000 neurons,
- deterministic simulation, group-level inspection, and stability tooling.

It does **not** contain a fly body, a world, senses, metabolism, a renderer, a
Windows overlay, persistence, or a dashboard. Those arrive in later phases. The
neural engine is a standalone library (`src/lib.rs`) and has no platform code.

## 2. Layering

```text
binaries (main.rs, brain_bench.rs, stability.rs)
            │
            ▼
circuit (groups, wiring, drive)     monitoring (read-only snapshots)
            │                                  ▲
            ▼                                  │
brain::network  ── simulation loop, CSR, delays, STDP integration
   │       │
   │       ├── brain::neuron     parameters, kinds
   │       ├── brain::synapse    packed connection records
   │       ├── brain::plasticity STDP math, soft bounds
   │       └── brain::learning   config, counters
   ▼
rng (deterministic xorshift64*)
```

The dependency direction is one-way. `network` knows about neurons, synapses,
plasticity, and learning; `circuit` drives the network; `monitoring` only reads
it. None of them know about rendering or Windows.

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
4. **STDP** (if enabled): decay traces, apply updates using traces from previous
   steps, then increment traces for the neurons that spiked this step.
5. **Schedule** outgoing currents for each spike at its synapse delays.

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

### 8.3 Limits

- One pair of time constants for all synapses.
- No triplet STDP, reward modulation, eligibility traces, or homeostatic
  scaling.
- Inhibitory STDP is the same magnitude rule as excitatory STDP. This is a
  simplification; phase 5 should consider inhibitory-specific rules.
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

`cargo test` runs 45 tests:

**Unit tests (32)** cover:

- neuron parameter validation and rheobase,
- exact single-pulse PSP peak (including equal time constants),
- synapse sign and validation,
- STDP parameter validation, trace decay, soft-bound behaviour, weight limits,
- learning counters,
- RNG determinism, ranges, and extremes,
- circuit group proportions, in-degree scaling, determinism, and consistency,
- group snapshots, connectivity matrix, weight summary, and activity traces.

**Integration tests (13)** use only the public API and specify behaviour:

- subthreshold integration,
- spike reset and refractory blocking,
- exponential synaptic current decay,
- exact delay timing,
- excitatory vs inhibitory current direction,
- STDP potentiation/depression order,
- STDP upper bound,
- disabling learning,
- CSR degrees,
- reproducible random wiring,
- invalid wiring rejection,
- one-step external currents.

The STDP order tests caught a reversed trace association during development;
they are intentionally behavioural rather than implementation-coupled.

## 12. Performance decisions

Current decisions (phases 1–2):

- **SoA + packed synapses + CSR.** Cache-friendly, no per-neuron allocation.
- **Pre-allocated delay ring and spike buffer.** No step-time allocation.
- **Single-threaded.** The rules say benchmark before parallelising. On the
  reference Ryzen 5 3400G, 10k neurons / 500k synapses with STDP run at about
  16k steps/s (0.062 ms/step), and the 10k phase-2 circuit runs at about 9k
  steps/s. Both are above the real-time requirement at `dt = 0.25 ms`. Rayon
  would add complexity without a demonstrated need yet.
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
| Body / physics | Phase 3; the brain must be validated first. |
| Senses | Phase 3; they will map world state to input currents/spikes. |
| Hunger, energy, sleep | Phase 4; motivational input, not scripted actions. |
| Reward / memory | Phase 5; STDP alone is not reward learning. |
| World, food, light | Phase 6. |
| Overlay / click-through | Phase 7; Windows-specific code must stay outside the brain. |
| Saves | Phase 7; versioned format and atomic writes are needed. |
| Dashboard | Phase 7/8; terminal inspection is enough for phase 1. |
| Sprites | Phase 3; no visual state exists yet. |

## 14. How later phases connect

- **Sensory encoding (phase 3/6):** convert visual/olfactory/tactile estimates
  into `add_input_pulse` calls or spikes from dedicated receptor groups. Sensory
  information must not directly set motor state.
- **Motor decoding (phase 3):** read activity from motor groups (for example
  filtered spike rates) and map it to forces/turning. The mapping is physical,
  not an animation script.
- **Motivation (phase 4):** hunger/energy should modulate sensory gain,
  background currents, or neuromodulatory signals that alter plasticity — not
  call `walk_to_food()`.
- **Memory (phase 5):** reward-modulated STDP, eligibility traces, and a
  spatial memory structure separate from the network. Keep it inside the
  simulation, no LLM.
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

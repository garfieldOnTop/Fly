//! The spiking network engine.
//!
//! ## Memory layout
//!
//! All per-neuron state lives in parallel `Vec`s (structure of arrays), never
//! in one heap object per neuron:
//!
//! ```text
//! v[i]  i_syn[i]  i_ext[i]  refractory[i]  pre_trace[i]  post_trace[i] ...
//! ```
//!
//! Synapses live in one packed `Vec<Synapse>`. Two compressed sparse row (CSR)
//! index tables provide fast outgoing and incoming traversal without giving
//! every neuron its own `Vec`:
//!
//! ```text
//! outgoing_offsets[i] .. outgoing_offsets[i + 1]  -> indices into synapses
//! incoming_offsets[j] .. incoming_offsets[j + 1]  -> indices into synapses
//! ```
//!
//! Outgoing traversal is used to deliver spikes and apply STDP potentiation.
//! Incoming traversal is used for STDP depression. The CSR tables are rebuilt
//! lazily when wiring changes and are then reused for every simulation step.
//!
//! ## Simulation step
//!
//! 1. Deliver currents scheduled for this step.
//! 2. Integrate every LIF neuron and collect spikes.
//! 3. Clear one-step external currents and decay synaptic currents.
//! 4. Apply STDP using traces from previous steps, then update the traces.
//! 5. Schedule outgoing synaptic currents at their delays.
//!
//! No allocation happens inside the step. Spike and delay buffers are
//! pre-allocated and reused.

use std::fmt;

use super::learning::{LearningConfig, LearningStats};
use super::neuron::{NeuronKind, NeuronParams};
use super::plasticity::decay_factor;
use super::synapse::{Synapse, SynapseKind};
use crate::rng::Rng;

/// Stable identifier for a neuron group (its index in the group list).
pub type GroupId = usize;

/// A named population of neurons sharing parameters and a transmitter type.
#[derive(Clone, Debug, PartialEq)]
pub struct NeuronGroup {
    /// Human-readable group name, unique within a network.
    pub name: String,
    /// Transmitter released by every neuron in this group.
    pub kind: NeuronKind,
    /// First neuron index (inclusive).
    pub start: usize,
    /// Last neuron index (exclusive).
    pub end: usize,
    /// LIF parameters shared by the group.
    pub params: NeuronParams,
}

impl NeuronGroup {
    /// Number of neurons in the group.
    pub fn len(&self) -> usize {
        self.end - self.start
    }

    /// Whether the group is empty (groups are never empty in practice).
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// Neuron indices in the group.
    pub fn range(&self) -> std::ops::Range<usize> {
        self.start..self.end
    }

    /// Whether a neuron index belongs to this group.
    pub fn contains(&self, neuron: usize) -> bool {
        (self.start..self.end).contains(&neuron)
    }
}

/// Description of a random projection between two groups.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RandomProjection {
    /// Probability of a connection for each ordered pair.
    pub probability: f32,
    /// Mean initial weight magnitude.
    pub weight_mean: f32,
    /// Uniform jitter added to the weight: +/- this amount.
    pub weight_jitter: f32,
    /// Minimum delay in simulation steps.
    pub delay_min_steps: u16,
    /// Maximum delay in simulation steps.
    pub delay_max_steps: u16,
}

impl RandomProjection {
    /// A projection with no jitter.
    pub fn uniform(
        probability: f32,
        weight: f32,
        delay_min_steps: u16,
        delay_max_steps: u16,
    ) -> Self {
        Self {
            probability,
            weight_mean: weight,
            weight_jitter: 0.0,
            delay_min_steps,
            delay_max_steps,
        }
    }

    fn validate(&self, max_delay_steps: usize) -> Result<(), NetworkError> {
        if !self.probability.is_finite() || !(0.0..=1.0).contains(&self.probability) {
            return Err(NetworkError::InvalidProjection(
                "probability must be finite and in [0, 1]",
            ));
        }
        if !self.weight_mean.is_finite() || self.weight_mean < 0.0 {
            return Err(NetworkError::InvalidProjection(
                "weight_mean must be finite and non-negative",
            ));
        }
        if !self.weight_jitter.is_finite() || self.weight_jitter < 0.0 {
            return Err(NetworkError::InvalidProjection(
                "weight_jitter must be finite and non-negative",
            ));
        }
        if self.delay_min_steps == 0
            || self.delay_max_steps < self.delay_min_steps
            || usize::from(self.delay_max_steps) > max_delay_steps
        {
            return Err(NetworkError::InvalidProjection(
                "delay range must be non-zero, ordered, and within the network maximum",
            ));
        }
        Ok(())
    }
}

/// Summary of a network's synaptic weights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeightStats {
    /// Number of synapses.
    pub count: usize,
    /// Smallest magnitude.
    pub min: f32,
    /// Largest magnitude.
    pub max: f32,
    /// Mean magnitude.
    pub mean: f32,
    /// Sum of magnitudes.
    pub total: f32,
}

/// Per-step information returned by [`Network::step`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepReport {
    /// Number of neurons in the network.
    pub neurons: usize,
    /// Number of neurons that spiked in this step.
    pub spikes: usize,
    /// Simulation time at the end of the step, in ms.
    pub time_ms: f64,
    /// Number of completed steps.
    pub step_count: u64,
}

/// Errors produced while building or driving a network.
#[derive(Clone, Debug, PartialEq)]
pub enum NetworkError {
    /// The timestep is not in the supported range.
    InvalidTimestep { dt_ms: f32 },
    /// The delay buffer configuration is invalid.
    InvalidMaxDelay { max_delay_steps: usize },
    /// A group was created with zero neurons.
    EmptyGroup,
    /// Group names must be unique.
    DuplicateGroup(String),
    /// A group id was not found.
    UnknownGroup(GroupId),
    /// A neuron index was not found.
    NeuronOutOfRange { index: usize, neurons: usize },
    /// A synapse delay is outside the configured window.
    InvalidDelay {
        delay_steps: u16,
        max_delay_steps: usize,
    },
    /// A synapse weight is negative or non-finite.
    InvalidWeight { weight: f32 },
    /// A synapse's kind does not match its presynaptic neuron.
    SynapseKindMismatch {
        pre: usize,
        expected: &'static str,
        actual: &'static str,
    },
    /// Autapses are rejected.
    Autapse { neuron: usize },
    /// A random projection configuration is invalid.
    InvalidProjection(&'static str),
    /// Neuron parameters failed validation.
    InvalidNeuronParams(&'static str),
    /// STDP parameters failed validation.
    InvalidLearningParams(&'static str),
    /// A synapse constructor rejected the input.
    InvalidSynapse(&'static str),
    /// An external current was non-finite.
    InvalidCurrent { current: f32 },
}

impl fmt::Display for NetworkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTimestep { dt_ms } => {
                write!(f, "invalid timestep {dt_ms} ms; expected 0 < dt <= 5 ms")
            }
            Self::InvalidMaxDelay { max_delay_steps } => write!(
                f,
                "invalid maximum delay {max_delay_steps} steps; expected 1..=4096"
            ),
            Self::EmptyGroup => write!(f, "a neuron group cannot be empty"),
            Self::DuplicateGroup(name) => write!(f, "duplicate neuron group name '{name}'"),
            Self::UnknownGroup(id) => write!(f, "unknown neuron group id {id}"),
            Self::NeuronOutOfRange { index, neurons } => {
                write!(
                    f,
                    "neuron index {index} out of range (network has {neurons})"
                )
            }
            Self::InvalidDelay {
                delay_steps,
                max_delay_steps,
            } => write!(
                f,
                "synapse delay {delay_steps} steps is outside 1..={max_delay_steps}"
            ),
            Self::InvalidWeight { weight } => {
                write!(
                    f,
                    "invalid synapse weight {weight}; expected finite and >= 0"
                )
            }
            Self::SynapseKindMismatch {
                pre,
                expected,
                actual,
            } => write!(
                f,
                "synapse kind {actual} does not match presynaptic neuron {pre} ({expected})"
            ),
            Self::Autapse { neuron } => {
                write!(f, "autapse on neuron {neuron} is not supported")
            }
            Self::InvalidProjection(reason) => write!(f, "invalid random projection: {reason}"),
            Self::InvalidNeuronParams(reason) => write!(f, "invalid neuron parameters: {reason}"),
            Self::InvalidLearningParams(reason) => {
                write!(f, "invalid learning parameters: {reason}")
            }
            Self::InvalidSynapse(reason) => write!(f, "invalid synapse: {reason}"),
            Self::InvalidCurrent { current } => {
                write!(f, "invalid external current {current}; expected finite")
            }
        }
    }
}

impl std::error::Error for NetworkError {}

/// Complete mutable state of a [`Network`].
///
/// The group layout and synapse topology must match the network being restored;
/// weights and all dynamic state may differ. This is the unit used by the
/// phase-7 save format.
#[derive(Clone, Debug, PartialEq)]
pub struct NetworkSnapshot {
    /// Simulation timestep in ms.
    pub dt_ms: f32,
    /// Maximum supported delay in steps.
    pub max_delay_steps: usize,
    /// Neuron groups, saved for validation against the rebuilt network.
    pub groups: Vec<NeuronGroup>,
    /// Packed synapses, including current weights.
    pub synapses: Vec<Synapse>,
    /// Membrane potentials in mV.
    pub v: Vec<f32>,
    /// Decaying synaptic currents in mV.
    pub i_syn: Vec<f32>,
    /// External currents awaiting the next step, in mV.
    pub i_ext: Vec<f32>,
    /// Remaining refractory time in ms.
    pub refractory_remaining: Vec<f32>,
    /// Time of the most recent spike per neuron, in ms.
    pub last_spike_time: Vec<f64>,
    /// Cumulative spike count per neuron.
    pub spike_count: Vec<u32>,
    /// Presynaptic STDP traces.
    pub pre_trace: Vec<f32>,
    /// Postsynaptic STDP traces.
    pub post_trace: Vec<f32>,
    /// Delayed event ring, laid out as `[slot][neuron]`.
    pub delay_buf: Vec<f32>,
    /// Current slot in the delayed event ring.
    pub delay_cursor: usize,
    /// Learning configuration.
    pub learning: LearningConfig,
    /// Cumulative learning counters.
    pub learning_stats: LearningStats,
    /// Current reward trace.
    pub reward_trace: f32,
    /// Neurons that spiked in the most recent step.
    pub last_spikes: Vec<u32>,
    /// Simulated time in ms.
    pub time_ms: f64,
    /// Completed simulation steps.
    pub step_count: u64,
}

/// A sparse spiking neural network with LIF neurons and STDP.
#[derive(Debug)]
pub struct Network {
    dt_ms: f32,
    max_delay_steps: usize,
    groups: Vec<NeuronGroup>,
    n: usize,

    // Per-neuron state (SoA).
    v: Vec<f32>,
    i_syn: Vec<f32>,
    i_ext: Vec<f32>,
    refractory_remaining: Vec<f32>,
    last_spike_time: Vec<f64>,
    spike_count: Vec<u32>,
    pre_trace: Vec<f32>,
    post_trace: Vec<f32>,

    // Synapses and CSR indices.
    synapses: Vec<Synapse>,
    outgoing_offsets: Vec<u32>,
    outgoing_indices: Vec<u32>,
    incoming_offsets: Vec<u32>,
    incoming_indices: Vec<u32>,
    csr_dirty: bool,

    // Delayed event buffer, laid out as [slot][neuron].
    delay_buf: Vec<f32>,
    delay_cursor: usize,

    learning: LearningConfig,
    learning_stats: LearningStats,
    reward_trace: f32,

    last_spikes: Vec<u32>,
    time_ms: f64,
    step_count: u64,
}

impl Network {
    /// Create an empty network.
    ///
    /// `dt_ms` must be in `(0, 5]`. `max_delay_steps` must be in `1..=4096` and
    /// determines the size of the delayed-event ring buffer. Add groups before
    /// wiring; adding a group later preserves pending events but resets the
    /// event ring layout.
    pub fn new(dt_ms: f32, max_delay_steps: usize) -> Result<Self, NetworkError> {
        if !dt_ms.is_finite() || dt_ms <= 0.0 || dt_ms > 5.0 {
            return Err(NetworkError::InvalidTimestep { dt_ms });
        }
        if max_delay_steps == 0 || max_delay_steps > 4096 {
            return Err(NetworkError::InvalidMaxDelay { max_delay_steps });
        }
        Ok(Self {
            dt_ms,
            max_delay_steps,
            groups: Vec::new(),
            n: 0,
            v: Vec::new(),
            i_syn: Vec::new(),
            i_ext: Vec::new(),
            refractory_remaining: Vec::new(),
            last_spike_time: Vec::new(),
            spike_count: Vec::new(),
            pre_trace: Vec::new(),
            post_trace: Vec::new(),
            synapses: Vec::new(),
            outgoing_offsets: Vec::new(),
            outgoing_indices: Vec::new(),
            incoming_offsets: Vec::new(),
            incoming_indices: Vec::new(),
            csr_dirty: true,
            delay_buf: Vec::new(),
            delay_cursor: 0,
            learning: LearningConfig::default(),
            learning_stats: LearningStats::default(),
            reward_trace: 0.0,
            last_spikes: Vec::new(),
            time_ms: 0.0,
            step_count: 0,
        })
    }

    // ---------------------------------------------------------------------
    // Construction
    // ---------------------------------------------------------------------

    /// Add a group of neurons and return its id.
    pub fn add_group(
        &mut self,
        name: impl Into<String>,
        count: usize,
        kind: NeuronKind,
        params: NeuronParams,
    ) -> Result<GroupId, NetworkError> {
        if count == 0 {
            return Err(NetworkError::EmptyGroup);
        }
        params
            .validate()
            .map_err(NetworkError::InvalidNeuronParams)?;

        let name = name.into();
        if self.groups.iter().any(|g| g.name == name) {
            return Err(NetworkError::DuplicateGroup(name));
        }

        let start = self.n;
        let end = start + count;
        let id = self.groups.len();

        self.groups.push(NeuronGroup {
            name,
            kind,
            start,
            end,
            params,
        });
        self.n = end;

        self.v.resize(end, params.v_rest);
        self.i_syn.resize(end, 0.0);
        self.i_ext.resize(end, 0.0);
        self.refractory_remaining.resize(end, 0.0);
        self.last_spike_time.resize(end, f64::NEG_INFINITY);
        self.spike_count.resize(end, 0);
        self.pre_trace.resize(end, 0.0);
        self.post_trace.resize(end, 0.0);
        self.last_spikes.reserve(count);
        self.rebuild_delay_buffer();

        Ok(id)
    }

    /// Look up a group id by name.
    pub fn group_id(&self, name: &str) -> Option<GroupId> {
        self.groups.iter().position(|g| g.name == name)
    }

    /// Add one synapse. The kind must match the presynaptic neuron type.
    ///
    /// Returns the synapse's index in the packed synapse array.
    #[allow(clippy::too_many_arguments)]
    pub fn add_synapse(
        &mut self,
        pre: usize,
        post: usize,
        weight: f32,
        kind: SynapseKind,
        delay_steps: u16,
    ) -> Result<usize, NetworkError> {
        self.check_neuron(pre)?;
        self.check_neuron(post)?;

        if !weight.is_finite() || weight < 0.0 {
            return Err(NetworkError::InvalidWeight { weight });
        }
        if delay_steps == 0 || usize::from(delay_steps) > self.max_delay_steps {
            return Err(NetworkError::InvalidDelay {
                delay_steps,
                max_delay_steps: self.max_delay_steps,
            });
        }
        if pre == post {
            return Err(NetworkError::Autapse { neuron: pre });
        }

        let pre_kind = self.neuron_kind(pre).expect("checked above");
        let expected = SynapseKind::from_neuron(pre_kind);
        if kind != expected {
            return Err(NetworkError::SynapseKindMismatch {
                pre,
                expected: expected.as_str(),
                actual: kind.as_str(),
            });
        }

        let synapse = Synapse::new(pre as u32, post as u32, weight, kind, delay_steps)
            .map_err(NetworkError::InvalidSynapse)?;
        let index = self.synapses.len();
        self.synapses.push(synapse);
        self.csr_dirty = true;
        Ok(index)
    }

    /// Wire a random projection between two groups.
    ///
    /// Every ordered pair of neurons is considered independently (except
    /// autapses). The presynaptic group's transmitter determines the synapse
    /// kind. Returns the number of synapses created.
    pub fn connect_random(
        &mut self,
        pre_group: GroupId,
        post_group: GroupId,
        projection: RandomProjection,
        rng: &mut Rng,
    ) -> Result<usize, NetworkError> {
        projection.validate(self.max_delay_steps)?;
        let pre = self
            .groups
            .get(pre_group)
            .ok_or(NetworkError::UnknownGroup(pre_group))?
            .clone();
        let post = self
            .groups
            .get(post_group)
            .ok_or(NetworkError::UnknownGroup(post_group))?
            .clone();

        let kind = SynapseKind::from_neuron(pre.kind);
        let mut created = 0usize;
        for pre_id in pre.range() {
            for post_id in post.range() {
                if pre_id == post_id {
                    continue;
                }
                if !rng.chance(projection.probability) {
                    continue;
                }
                let jitter = if projection.weight_jitter > 0.0 {
                    rng.range_f32(-projection.weight_jitter, projection.weight_jitter)
                } else {
                    0.0
                };
                let weight = (projection.weight_mean + jitter).max(0.0);
                let delay = rng.range_u16(projection.delay_min_steps, projection.delay_max_steps);
                self.add_synapse(pre_id, post_id, weight, kind, delay)?;
                created += 1;
            }
        }
        Ok(created)
    }

    /// Rebuild the CSR index tables. Called automatically before a step when
    /// wiring changed.
    pub fn finalize(&mut self) {
        if self.csr_dirty {
            self.rebuild_csr();
        }
    }

    // ---------------------------------------------------------------------
    // Simulation
    // ---------------------------------------------------------------------

    /// Advance the network by one timestep.
    pub fn step(&mut self) -> StepReport {
        self.finalize();
        self.last_spikes.clear();

        if self.n > 0 {
            self.deliver_scheduled_currents();
            self.integrate_neurons();
            self.i_ext.fill(0.0);
            self.decay_synaptic_currents();
            self.decay_reward_trace();
            if self.learning.enabled {
                self.apply_stdp();
            }
            self.schedule_spikes();
        }

        self.step_count += 1;
        self.time_ms += f64::from(self.dt_ms);

        StepReport {
            neurons: self.n,
            spikes: self.last_spikes.len(),
            time_ms: self.time_ms,
            step_count: self.step_count,
        }
    }

    fn deliver_scheduled_currents(&mut self) {
        let n = self.n;
        let base = self.delay_cursor * n;
        let (i_syn, delay_buf) = (&mut self.i_syn, &mut self.delay_buf);
        for (current, scheduled) in i_syn.iter_mut().zip(&mut delay_buf[base..base + n]) {
            *current += *scheduled;
            *scheduled = 0.0;
        }
        self.delay_cursor += 1;
        if self.delay_cursor == self.max_delay_steps {
            self.delay_cursor = 0;
        }
    }

    fn integrate_neurons(&mut self) {
        let dt_ms = self.dt_ms;
        let time_ms = self.time_ms;
        for group in &self.groups {
            let params = group.params;
            let start = group.start;
            let range = group.range();
            // Per-group slices keep the inner loop bounds-check free: zipping the
            // parallel SoA arrays means the compiler no longer indexes six
            // separate vectors with one unchecked position.
            let v = &mut self.v[range.clone()];
            let i_syn = &self.i_syn[range.clone()];
            let i_ext = &self.i_ext[range.clone()];
            let refractory = &mut self.refractory_remaining[range.clone()];
            let last_spike_time = &mut self.last_spike_time[range.clone()];
            let spike_count = &mut self.spike_count[range];
            let last_spikes = &mut self.last_spikes;
            for (offset, (((((voltage, syn), ext), refractory), spike_time), count)) in v
                .iter_mut()
                .zip(i_syn)
                .zip(i_ext)
                .zip(refractory)
                .zip(last_spike_time)
                .zip(spike_count)
                .enumerate()
            {
                if *refractory > 0.0 {
                    *refractory = (*refractory - dt_ms).max(0.0);
                    continue;
                }

                let current = *syn + *ext;
                let dv = (dt_ms / params.tau_m) * (-(*voltage - params.v_rest) + current);
                let mut next = (*voltage + dv).max(params.v_min);

                if next >= params.v_threshold {
                    next = params.v_reset;
                    *refractory = params.refractory_ms;
                    *spike_time = time_ms;
                    *count = count.saturating_add(1);
                    last_spikes.push((start + offset) as u32);
                }
                *voltage = next;
            }
        }
    }

    fn decay_synaptic_currents(&mut self) {
        for group in &self.groups {
            let decay = decay_factor(self.dt_ms, group.params.tau_syn);
            for current in &mut self.i_syn[group.range()] {
                *current *= decay;
            }
        }
    }

    fn apply_stdp(&mut self) {
        let stdp = self.learning.stdp;
        let reward = if self.learning.reward.enabled {
            self.reward_trace.max(0.0)
        } else {
            0.0
        };
        let ltp_scale = 1.0 + reward * self.learning.reward.ltp_gain;
        let ltd_scale = 1.0 + reward * self.learning.reward.ltd_gain;
        let rewarded = reward > 0.0;

        let pre_decay = decay_factor(self.dt_ms, stdp.tau_plus_ms);
        let post_decay = decay_factor(self.dt_ms, stdp.tau_minus_ms);
        for trace in &mut self.pre_trace {
            *trace *= pre_decay;
        }
        for trace in &mut self.post_trace {
            *trace *= post_decay;
        }

        // Updates read traces produced by *previous* steps. Traces are bumped
        // only after every spike of this step has been processed.
        //
        // Standard pair rule:
        //   * a presynaptic spike depresses synapses whose target fired
        //     recently (post-before-pre),
        //   * a postsynaptic spike potentiates synapses whose source fired
        //     recently (pre-before-post).
        //
        // Reward scales the excitatory update magnitude. Inhibitory synapses
        // keep the unmodulated rule so the excitation/inhibition balance stays
        // stable while an association is being learned.
        for spike_index in 0..self.last_spikes.len() {
            let neuron = self.last_spikes[spike_index] as usize;

            // Depression: this neuron fired after its presynaptic partners.
            let start = self.outgoing_offsets[neuron] as usize;
            let end = self.outgoing_offsets[neuron + 1] as usize;
            for index in start..end {
                let synapse_index = self.outgoing_indices[index] as usize;
                let post = self.synapses[synapse_index].post as usize;
                let kind = self.synapses[synapse_index].kind;
                let limit = stdp.weight_limit(kind);
                let old = self.synapses[synapse_index].weight;
                let mut delta = stdp.ltd_decrement(self.post_trace[post], old, limit);
                let rewarded_update = rewarded && kind == SynapseKind::Excitatory;
                if rewarded_update {
                    delta *= ltd_scale;
                }
                if delta > 0.0 {
                    let raw = old - delta;
                    let new = stdp.clamp_weight(raw, limit);
                    self.synapses[synapse_index].weight = new;
                    self.learning_stats.depression_updates += 1;
                    if rewarded_update {
                        self.learning_stats.rewarded_updates += 1;
                    }
                    if new != raw {
                        self.learning_stats.clamped_updates += 1;
                    }
                }
            }

            // Potentiation: this neuron fired after its presynaptic partners.
            let start = self.incoming_offsets[neuron] as usize;
            let end = self.incoming_offsets[neuron + 1] as usize;
            for index in start..end {
                let synapse_index = self.incoming_indices[index] as usize;
                let pre = self.synapses[synapse_index].pre as usize;
                let kind = self.synapses[synapse_index].kind;
                let limit = stdp.weight_limit(kind);
                let old = self.synapses[synapse_index].weight;
                let mut delta = stdp.ltp_increment(self.pre_trace[pre], old, limit);
                let rewarded_update = rewarded && kind == SynapseKind::Excitatory;
                if rewarded_update {
                    delta *= ltp_scale;
                }
                if delta > 0.0 {
                    let raw = old + delta;
                    let new = stdp.clamp_weight(raw, limit);
                    self.synapses[synapse_index].weight = new;
                    self.learning_stats.potentiation_updates += 1;
                    if rewarded_update {
                        self.learning_stats.rewarded_updates += 1;
                    }
                    if new != raw {
                        self.learning_stats.clamped_updates += 1;
                    }
                }
            }
        }

        for &spike in &self.last_spikes {
            let neuron = spike as usize;
            self.pre_trace[neuron] += 1.0;
            self.post_trace[neuron] += 1.0;
        }
    }

    fn decay_reward_trace(&mut self) {
        if !self.learning.reward.enabled {
            self.reward_trace = 0.0;
            return;
        }
        let decay = decay_factor(self.dt_ms, self.learning.reward.tau_ms);
        self.reward_trace = (self.reward_trace * decay).clamp(0.0, self.learning.reward.max_trace);
        if self.reward_trace < 1e-6 {
            self.reward_trace = 0.0;
        }
    }

    fn schedule_spikes(&mut self) {
        let n = self.n;
        let cursor = self.delay_cursor;
        let max_delay = self.max_delay_steps;
        for spike_index in 0..self.last_spikes.len() {
            let neuron = self.last_spikes[spike_index] as usize;
            let start = self.outgoing_offsets[neuron] as usize;
            let end = self.outgoing_offsets[neuron + 1] as usize;
            for index in start..end {
                let synapse = &self.synapses[self.outgoing_indices[index] as usize];
                // `delay_steps` is validated to 1..=max_delay_steps and `cursor`
                // is in 0..max_delay_steps, so the sum is less than 2 * max and
                // one conditional subtract replaces a per-synapse modulo.
                let mut slot = cursor + usize::from(synapse.delay_steps) - 1;
                if slot >= max_delay {
                    slot -= max_delay;
                }
                self.delay_buf[slot * n + synapse.post as usize] += synapse.signed_weight();
            }
        }
    }

    // ---------------------------------------------------------------------
    // Inputs and configuration
    // ---------------------------------------------------------------------

    /// Add a current (mV) for the *next* integration step only.
    ///
    /// External currents are cleared automatically after each step, unlike
    /// synaptic currents which decay with `tau_syn`.
    pub fn add_external_current(
        &mut self,
        neuron: usize,
        current: f32,
    ) -> Result<(), NetworkError> {
        self.check_neuron(neuron)?;
        if !current.is_finite() {
            return Err(NetworkError::InvalidCurrent { current });
        }
        self.i_ext[neuron] += current;
        Ok(())
    }

    /// Add one current (mV) to every neuron in `range` for the next step.
    ///
    /// This is the range form of [`Network::add_external_current`]: it validates
    /// the range and the current once, then adds through a slice. Tonic drive and
    /// receptor pools cover whole contiguous groups, so they use this instead of
    /// one checked call per neuron.
    pub fn add_external_current_range(
        &mut self,
        range: std::ops::Range<usize>,
        current: f32,
    ) -> Result<(), NetworkError> {
        if range.start > range.end {
            return Err(NetworkError::NeuronOutOfRange {
                index: range.start,
                neurons: self.n,
            });
        }
        if range.end > self.n {
            return Err(NetworkError::NeuronOutOfRange {
                index: range.end,
                neurons: self.n,
            });
        }
        if !current.is_finite() {
            return Err(NetworkError::InvalidCurrent { current });
        }
        for value in &mut self.i_ext[range] {
            *value += current;
        }
        Ok(())
    }

    /// Add a decaying input pulse to the synaptic current pool.
    ///
    /// This is the right entry point for simulated receptor currents (for
    /// example a photoreceptor or olfactory receptor response): the pulse is
    /// integrated and decays with the group's `tau_syn`, without pretending a
    /// synapse exists. It is also useful for experimental stimulation.
    pub fn add_input_pulse(&mut self, neuron: usize, current: f32) -> Result<(), NetworkError> {
        self.check_neuron(neuron)?;
        if !current.is_finite() {
            return Err(NetworkError::InvalidCurrent { current });
        }
        self.i_syn[neuron] += current;
        Ok(())
    }

    /// Enable or disable STDP without discarding weights or traces.
    pub fn set_learning_enabled(&mut self, enabled: bool) {
        self.learning.enabled = enabled;
    }

    /// Current learning configuration.
    pub fn learning(&self) -> &LearningConfig {
        &self.learning
    }

    /// Cumulative learning counters.
    pub fn learning_stats(&self) -> LearningStats {
        self.learning_stats
    }

    /// Reset the cumulative learning counters.
    pub fn reset_learning_stats(&mut self) {
        self.learning_stats = LearningStats::default();
    }

    /// Replace STDP parameters after validating them.
    pub fn set_stdp_params(
        &mut self,
        params: super::plasticity::StdpParams,
    ) -> Result<(), NetworkError> {
        params
            .validate()
            .map_err(NetworkError::InvalidLearningParams)?;
        self.learning.stdp = params;
        Ok(())
    }

    /// Replace reward-modulation parameters after validating them.
    pub fn set_reward_params(
        &mut self,
        params: super::learning::RewardConfig,
    ) -> Result<(), NetworkError> {
        params
            .validate()
            .map_err(NetworkError::InvalidLearningParams)?;
        self.learning.reward = params;
        self.reward_trace = self.reward_trace.min(params.max_trace).max(0.0);
        Ok(())
    }

    /// Current reward-modulation parameters.
    pub fn reward_config(&self) -> &super::learning::RewardConfig {
        &self.learning.reward
    }

    /// Raise the global reward trace by `amount`, clamped to `max_trace`.
    ///
    /// Returns the new trace. A non-finite or non-positive amount is ignored.
    /// The trace decays automatically on every simulation step.
    pub fn apply_reward(&mut self, amount: f32) -> f32 {
        if !self.learning.reward.enabled || !amount.is_finite() || amount <= 0.0 {
            return self.reward_trace;
        }
        self.reward_trace = (self.reward_trace + amount).clamp(0.0, self.learning.reward.max_trace);
        self.reward_trace
    }

    /// Current reward trace.
    pub fn reward_trace(&self) -> f32 {
        self.reward_trace
    }

    /// Clear the reward trace without touching weights.
    pub fn clear_reward(&mut self) {
        self.reward_trace = 0.0;
    }

    // ---------------------------------------------------------------------
    // Inspection
    // ---------------------------------------------------------------------

    /// Simulation timestep in ms.
    pub fn dt_ms(&self) -> f32 {
        self.dt_ms
    }

    /// Maximum supported synaptic delay in steps.
    pub fn max_delay_steps(&self) -> usize {
        self.max_delay_steps
    }

    /// Simulated time in ms.
    pub fn time_ms(&self) -> f64 {
        self.time_ms
    }

    /// Simulated time in seconds.
    pub fn simulated_seconds(&self) -> f64 {
        self.time_ms / 1000.0
    }

    /// Number of completed simulation steps.
    pub fn step_count(&self) -> u64 {
        self.step_count
    }

    /// Number of neurons.
    pub fn neurons(&self) -> usize {
        self.n
    }

    /// Number of synapses.
    pub fn synapse_count(&self) -> usize {
        self.synapses.len()
    }

    /// All neuron groups.
    pub fn groups(&self) -> &[NeuronGroup] {
        &self.groups
    }

    /// Look up a group.
    pub fn group(&self, id: GroupId) -> Option<&NeuronGroup> {
        self.groups.get(id)
    }

    /// Read-only access to the packed synapse array.
    pub fn synapses(&self) -> &[Synapse] {
        &self.synapses
    }

    /// Read-only access to one synapse.
    pub fn synapse(&self, index: usize) -> Option<&Synapse> {
        self.synapses.get(index)
    }

    /// Neuron indices that spiked in the most recent step.
    pub fn last_spikes(&self) -> &[u32] {
        &self.last_spikes
    }

    /// Membrane potential in mV.
    pub fn neuron_voltage(&self, neuron: usize) -> Option<f32> {
        self.v.get(neuron).copied()
    }

    /// Decaying synaptic current in mV.
    pub fn synaptic_current(&self, neuron: usize) -> Option<f32> {
        self.i_syn.get(neuron).copied()
    }

    /// External current awaiting the next step, in mV.
    pub fn external_current(&self, neuron: usize) -> Option<f32> {
        self.i_ext.get(neuron).copied()
    }

    /// Remaining refractory time in ms.
    pub fn refractory_remaining(&self, neuron: usize) -> Option<f32> {
        self.refractory_remaining.get(neuron).copied()
    }

    /// Number of spikes emitted since the network was created.
    pub fn neuron_spike_count(&self, neuron: usize) -> Option<u32> {
        self.spike_count.get(neuron).copied()
    }

    /// Time of the most recent spike, or `-inf`.
    pub fn neuron_last_spike_time(&self, neuron: usize) -> Option<f64> {
        self.last_spike_time.get(neuron).copied()
    }

    /// Firing rate since the start of the simulation, in Hz.
    pub fn neuron_firing_rate_hz(&self, neuron: usize) -> Option<f64> {
        if self.time_ms <= 0.0 {
            return Some(0.0);
        }
        self.neuron_spike_count(neuron)
            .map(|count| f64::from(count) * 1000.0 / self.time_ms)
    }

    /// Presynaptic neuron kind.
    pub fn neuron_kind(&self, neuron: usize) -> Option<NeuronKind> {
        self.groups
            .iter()
            .find(|group| group.contains(neuron))
            .map(|group| group.kind)
    }

    /// Group containing a neuron.
    pub fn group_of(&self, neuron: usize) -> Option<&NeuronGroup> {
        self.groups.iter().find(|group| group.contains(neuron))
    }

    /// Total spikes emitted since the network was created.
    pub fn total_spikes(&self) -> u64 {
        self.spike_count.iter().map(|&c| u64::from(c)).sum()
    }

    /// Number of outgoing synapses from a neuron.
    ///
    /// If wiring changed and the CSR has not been rebuilt, this counts the
    /// packed array directly.
    pub fn outgoing_degree(&self, neuron: usize) -> Option<usize> {
        self.check_neuron(neuron).ok()?;
        if self.csr_dirty {
            return Some(
                self.synapses
                    .iter()
                    .filter(|s| s.pre as usize == neuron)
                    .count(),
            );
        }
        Some(self.outgoing_offsets[neuron + 1] as usize - self.outgoing_offsets[neuron] as usize)
    }

    /// Number of incoming synapses to a neuron.
    pub fn incoming_degree(&self, neuron: usize) -> Option<usize> {
        self.check_neuron(neuron).ok()?;
        if self.csr_dirty {
            return Some(
                self.synapses
                    .iter()
                    .filter(|s| s.post as usize == neuron)
                    .count(),
            );
        }
        Some(self.incoming_offsets[neuron + 1] as usize - self.incoming_offsets[neuron] as usize)
    }

    /// Summary of synaptic weight magnitudes.
    pub fn weight_stats(&self) -> WeightStats {
        if self.synapses.is_empty() {
            return WeightStats {
                count: 0,
                min: 0.0,
                max: 0.0,
                mean: 0.0,
                total: 0.0,
            };
        }
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        let mut total = 0.0;
        for synapse in &self.synapses {
            min = min.min(synapse.weight);
            max = max.max(synapse.weight);
            total += synapse.weight;
        }
        WeightStats {
            count: self.synapses.len(),
            min,
            max,
            mean: total / self.synapses.len() as f32,
            total,
        }
    }

    /// Rough heap footprint of the network's vectors, excluding allocator
    /// overhead and group names.
    pub fn memory_bytes_estimate(&self) -> usize {
        use std::mem::size_of;

        self.v.capacity() * size_of::<f32>()
            + self.i_syn.capacity() * size_of::<f32>()
            + self.i_ext.capacity() * size_of::<f32>()
            + self.refractory_remaining.capacity() * size_of::<f32>()
            + self.pre_trace.capacity() * size_of::<f32>()
            + self.post_trace.capacity() * size_of::<f32>()
            + self.last_spike_time.capacity() * size_of::<f64>()
            + self.spike_count.capacity() * size_of::<u32>()
            + self.synapses.capacity() * size_of::<Synapse>()
            + self.outgoing_offsets.capacity() * size_of::<u32>()
            + self.outgoing_indices.capacity() * size_of::<u32>()
            + self.incoming_offsets.capacity() * size_of::<u32>()
            + self.incoming_indices.capacity() * size_of::<u32>()
            + self.delay_buf.capacity() * size_of::<f32>()
            + self.last_spikes.capacity() * size_of::<u32>()
    }

    /// Capture every piece of mutable network state.
    pub fn snapshot(&self) -> NetworkSnapshot {
        NetworkSnapshot {
            dt_ms: self.dt_ms,
            max_delay_steps: self.max_delay_steps,
            groups: self.groups.clone(),
            synapses: self.synapses.clone(),
            v: self.v.clone(),
            i_syn: self.i_syn.clone(),
            i_ext: self.i_ext.clone(),
            refractory_remaining: self.refractory_remaining.clone(),
            last_spike_time: self.last_spike_time.clone(),
            spike_count: self.spike_count.clone(),
            pre_trace: self.pre_trace.clone(),
            post_trace: self.post_trace.clone(),
            delay_buf: self.delay_buf.clone(),
            delay_cursor: self.delay_cursor,
            learning: self.learning,
            learning_stats: self.learning_stats,
            reward_trace: self.reward_trace,
            last_spikes: self.last_spikes.clone(),
            time_ms: self.time_ms,
            step_count: self.step_count,
        }
    }

    /// Restore mutable state from a snapshot.
    ///
    /// The snapshot must describe the same group layout, neuron count, synapse
    /// topology, timestep, and delay window as this network. Weights and all
    /// dynamic state are replaced. The CSR tables are rebuilt afterwards.
    ///
    /// # Errors
    ///
    /// Returns a short reason when the snapshot is malformed or does not match
    /// this network.
    pub fn restore(&mut self, snapshot: &NetworkSnapshot) -> Result<(), &'static str> {
        if snapshot.dt_ms != self.dt_ms {
            return Err("snapshot timestep does not match network");
        }
        if snapshot.max_delay_steps != self.max_delay_steps {
            return Err("snapshot delay window does not match network");
        }
        if snapshot.groups != self.groups {
            return Err("snapshot group layout does not match network");
        }
        if snapshot.synapses.len() != self.synapses.len() {
            return Err("snapshot synapse count does not match network");
        }
        for (saved, current) in snapshot.synapses.iter().zip(&self.synapses) {
            if saved.pre != current.pre
                || saved.post != current.post
                || saved.kind != current.kind
                || saved.delay_steps != current.delay_steps
            {
                return Err("snapshot synapse topology does not match network");
            }
            if !saved.weight.is_finite() || saved.weight < 0.0 {
                return Err("snapshot contains an invalid synapse weight");
            }
        }

        let n = self.n;
        for (name, values) in [
            ("membrane potential", &snapshot.v),
            ("synaptic current", &snapshot.i_syn),
            ("external current", &snapshot.i_ext),
            ("refractory time", &snapshot.refractory_remaining),
            ("presynaptic trace", &snapshot.pre_trace),
            ("postsynaptic trace", &snapshot.post_trace),
        ] {
            if values.len() != n {
                return Err(match name {
                    "membrane potential" => "snapshot membrane potential count does not match",
                    "synaptic current" => "snapshot synaptic current count does not match",
                    "external current" => "snapshot external current count does not match",
                    "refractory time" => "snapshot refractory count does not match",
                    "presynaptic trace" => "snapshot presynaptic trace count does not match",
                    _ => "snapshot postsynaptic trace count does not match",
                });
            }
            if !values.iter().all(|value| value.is_finite()) {
                return Err(match name {
                    "membrane potential" => "snapshot contains a non-finite membrane potential",
                    "synaptic current" => "snapshot contains a non-finite synaptic current",
                    "external current" => "snapshot contains a non-finite external current",
                    "refractory time" => "snapshot contains a non-finite refractory time",
                    "presynaptic trace" => "snapshot contains a non-finite presynaptic trace",
                    _ => "snapshot contains a non-finite postsynaptic trace",
                });
            }
        }
        if snapshot
            .refractory_remaining
            .iter()
            .any(|value| *value < 0.0)
        {
            return Err("snapshot contains a negative refractory time");
        }
        if snapshot
            .pre_trace
            .iter()
            .chain(&snapshot.post_trace)
            .any(|value| *value < 0.0)
        {
            return Err("snapshot contains a negative STDP trace");
        }
        if snapshot.last_spike_time.len() != n
            || !snapshot
                .last_spike_time
                .iter()
                .all(|value| value.is_finite() || *value == f64::NEG_INFINITY)
        {
            return Err("snapshot last-spike times are invalid");
        }
        if snapshot.spike_count.len() != n {
            return Err("snapshot spike-count count does not match");
        }
        if snapshot.delay_buf.len() != self.max_delay_steps * n
            || !snapshot.delay_buf.iter().all(|value| value.is_finite())
        {
            return Err("snapshot delay buffer is invalid");
        }
        if snapshot.delay_cursor >= self.max_delay_steps {
            return Err("snapshot delay cursor is out of range");
        }
        if snapshot.learning.validate().is_err() {
            return Err("snapshot learning configuration is invalid");
        }
        if !snapshot.reward_trace.is_finite() || snapshot.reward_trace < 0.0 {
            return Err("snapshot reward trace is invalid");
        }
        if !snapshot.time_ms.is_finite() || snapshot.time_ms < 0.0 {
            return Err("snapshot time is invalid");
        }
        if snapshot
            .last_spikes
            .iter()
            .any(|&neuron| neuron as usize >= n)
        {
            return Err("snapshot spike index is out of range");
        }

        self.synapses = snapshot.synapses.clone();
        self.v = snapshot.v.clone();
        self.i_syn = snapshot.i_syn.clone();
        self.i_ext = snapshot.i_ext.clone();
        self.refractory_remaining = snapshot.refractory_remaining.clone();
        self.last_spike_time = snapshot.last_spike_time.clone();
        self.spike_count = snapshot.spike_count.clone();
        self.pre_trace = snapshot.pre_trace.clone();
        self.post_trace = snapshot.post_trace.clone();
        self.delay_buf = snapshot.delay_buf.clone();
        self.delay_cursor = snapshot.delay_cursor;
        self.learning = snapshot.learning;
        self.learning_stats = snapshot.learning_stats;
        self.reward_trace = snapshot.reward_trace;
        self.last_spikes = snapshot.last_spikes.clone();
        self.time_ms = snapshot.time_ms;
        self.step_count = snapshot.step_count;
        self.csr_dirty = true;
        self.rebuild_csr();
        Ok(())
    }

    // ---------------------------------------------------------------------
    // Internals
    // ---------------------------------------------------------------------

    fn check_neuron(&self, neuron: usize) -> Result<(), NetworkError> {
        if neuron >= self.n {
            return Err(NetworkError::NeuronOutOfRange {
                index: neuron,
                neurons: self.n,
            });
        }
        Ok(())
    }

    fn rebuild_delay_buffer(&mut self) {
        let old_n = self
            .delay_buf
            .len()
            .checked_div(self.max_delay_steps)
            .unwrap_or(0);
        let mut buffer = vec![0.0f32; self.max_delay_steps * self.n];
        if old_n > 0 {
            let copy_n = old_n.min(self.n);
            for slot in 0..self.max_delay_steps {
                let src = slot * old_n;
                let dst = slot * self.n;
                buffer[dst..dst + copy_n].copy_from_slice(&self.delay_buf[src..src + copy_n]);
            }
        }
        self.delay_buf = buffer;
        self.delay_cursor = 0;
    }

    fn rebuild_csr(&mut self) {
        let n = self.n;
        let synapse_count = self.synapses.len();
        let mut outgoing_counts = vec![0u32; n + 1];
        let mut incoming_counts = vec![0u32; n + 1];

        for synapse in &self.synapses {
            outgoing_counts[synapse.pre as usize + 1] += 1;
            incoming_counts[synapse.post as usize + 1] += 1;
        }
        for i in 0..n {
            outgoing_counts[i + 1] += outgoing_counts[i];
            incoming_counts[i + 1] += incoming_counts[i];
        }

        let mut outgoing_indices = vec![0u32; synapse_count];
        let mut incoming_indices = vec![0u32; synapse_count];
        let mut outgoing_cursor = outgoing_counts.clone();
        let mut incoming_cursor = incoming_counts.clone();

        for (index, synapse) in self.synapses.iter().enumerate() {
            let pre = synapse.pre as usize;
            let post = synapse.post as usize;
            outgoing_indices[outgoing_cursor[pre] as usize] = index as u32;
            outgoing_cursor[pre] += 1;
            incoming_indices[incoming_cursor[post] as usize] = index as u32;
            incoming_cursor[post] += 1;
        }

        self.outgoing_offsets = outgoing_counts;
        self.outgoing_indices = outgoing_indices;
        self.incoming_offsets = incoming_counts;
        self.incoming_indices = incoming_indices;
        self.csr_dirty = false;
    }
}

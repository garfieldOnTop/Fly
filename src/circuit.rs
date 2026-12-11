//! Reusable cortical circuit used by the demo and validation runs.
//!
//! Phase 1 hard-coded a 100-neuron network in the demo binary. Phase 2 needs
//! the same circuit at 100, 1,000 and 10,000 neurons, plus a repeatable drive,
//! so the construction lives in the library.
//!
//! The circuit has three groups:
//!
//! * `sensory` — external input enters here,
//! * `local` — recurrent excitatory processing,
//! * `inhibitory` — feedback inhibition.
//!
//! Group sizes keep fixed proportions (12% sensory, 25% inhibitory, the rest
//! local). Connection probabilities are scaled down with network size so the
//! expected in-degree stays close to the 100-neuron reference. This keeps the
//! dynamics comparable across scales; it is not a claim that biological brains
//! keep a constant in-degree.
//!
//! The drive is deliberately input, not behaviour: tonic currents, Poisson
//! receptor pulses, and a stimulus window. The network decides what its neurons
//! do with those currents.

use crate::brain::{
    GroupId, Network, NetworkError, NeuronKind, NeuronParams, RandomProjection, SynapseKind,
};
use crate::rng::Rng;

/// Start of the standard stimulus window in the demo, in ms.
pub const STIM_START_MS: f64 = 500.0;
/// End of the standard stimulus window in the demo, in ms.
pub const STIM_END_MS: f64 = 1500.0;

/// Configuration for [`build_circuit`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CircuitConfig {
    /// Total neuron count.
    pub neurons: usize,
    /// Simulation timestep in ms.
    pub dt_ms: f32,
    /// Deterministic wiring seed.
    pub seed: u64,
    /// Whether STDP starts enabled.
    pub plasticity: bool,
}

impl CircuitConfig {
    /// A circuit with the standard phase-2 timestep.
    pub fn new(neurons: usize) -> Self {
        Self {
            neurons,
            dt_ms: 0.25,
            seed: 42,
            plasticity: true,
        }
    }

    /// Validate the high-level configuration before building.
    pub fn validate(&self) -> Result<(), NetworkError> {
        if self.neurons < 12 {
            return Err(NetworkError::InvalidProjection(
                "a circuit needs at least 12 neurons",
            ));
        }
        Ok(())
    }
}

/// Group ids inside a [`Circuit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CircuitGroups {
    /// External-input group.
    pub sensory: GroupId,
    /// Recurrent excitatory group.
    pub local: GroupId,
    /// Feedback inhibitory group.
    pub inhibitory: GroupId,
}

/// One projection's wiring report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProjectionReport {
    /// Human-readable projection name.
    pub name: &'static str,
    /// Number of synapses created.
    pub synapses: usize,
}

/// A built circuit plus precomputed neuron indices for fast driving.
#[derive(Debug)]
pub struct Circuit {
    /// The spiking network.
    pub network: Network,
    /// Group ids.
    pub groups: CircuitGroups,
    /// Indices of sensory neurons.
    pub sensory_neurons: Vec<usize>,
    /// Indices of local excitatory neurons.
    pub local_neurons: Vec<usize>,
    /// Indices of inhibitory neurons.
    pub inhibitory_neurons: Vec<usize>,
    /// Wiring report, one entry per projection.
    pub projections: Vec<ProjectionReport>,
    /// Drive parameters.
    pub drive: DriveConfig,
    background_draws: usize,
}

impl Circuit {
    /// Total neuron count.
    pub fn neurons(&self) -> usize {
        self.network.neurons()
    }

    /// Total synapse count.
    pub fn synapses(&self) -> usize {
        self.network.synapse_count()
    }

    /// Whether the standard demo stimulus window is active at `time_ms`.
    pub fn stimulus_active(time_ms: f64) -> bool {
        (STIM_START_MS..STIM_END_MS).contains(&time_ms)
    }

    /// Apply one step of external drive.
    ///
    /// This must be called immediately before [`Network::step`]. It adds tonic
    /// currents, Poisson receptor pulses, and low-level background drive. It
    /// never sets motor state or selects a behaviour.
    pub fn drive(&mut self, rng: &mut Rng, stimulated: bool) -> Result<(), NetworkError> {
        let dt = self.network.dt_ms();
        let sensory_rate_hz = if stimulated {
            self.drive.sensory_stimulated_hz
        } else {
            self.drive.sensory_baseline_hz
        };
        let sensory_event_probability = sensory_rate_hz * dt / 1000.0;

        for &neuron in &self.sensory_neurons {
            self.network
                .add_external_current(neuron, self.drive.sensory_tonic_mv)?;
            if rng.chance(sensory_event_probability) {
                self.network
                    .add_input_pulse(neuron, self.drive.sensory_kick_mv)?;
            }
        }

        for &neuron in &self.local_neurons {
            self.network
                .add_external_current(neuron, self.drive.local_tonic_mv)?;
        }

        for &neuron in &self.inhibitory_neurons {
            self.network
                .add_external_current(neuron, self.drive.inhibitory_tonic_mv)?;
        }

        // Low-rate ambient drive. The number of draws scales with the local
        // population so the per-neuron event rate is constant across scales.
        let background_probability = 30.0 * dt / 1000.0;
        for _ in 0..self.background_draws {
            let target = self.local_neurons[rng.range_usize(0, self.local_neurons.len() - 1)];
            if rng.chance(background_probability) {
                self.network
                    .add_input_pulse(target, self.drive.background_kick_mv)?;
            }
        }

        Ok(())
    }
}

/// External drive parameters for a circuit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DriveConfig {
    /// Tonic current on sensory neurons, mV.
    pub sensory_tonic_mv: f32,
    /// Amplitude of each sensory receptor pulse, mV.
    pub sensory_kick_mv: f32,
    /// Sensory Poisson rate outside the stimulus window, Hz.
    pub sensory_baseline_hz: f32,
    /// Sensory Poisson rate inside the stimulus window, Hz.
    pub sensory_stimulated_hz: f32,
    /// Tonic current on local excitatory neurons, mV.
    pub local_tonic_mv: f32,
    /// Tonic current on inhibitory neurons, mV.
    pub inhibitory_tonic_mv: f32,
    /// Amplitude of ambient local pulses, mV.
    pub background_kick_mv: f32,
}

impl Default for DriveConfig {
    fn default() -> Self {
        Self {
            sensory_tonic_mv: 6.0,
            sensory_kick_mv: 55.0,
            sensory_baseline_hz: 40.0,
            sensory_stimulated_hz: 100.0,
            local_tonic_mv: 8.0,
            inhibitory_tonic_mv: 2.0,
            background_kick_mv: 35.0,
        }
    }
}

/// Build the standard three-group circuit.
///
/// The 100-neuron configuration reproduces the phase-1 demo. Larger
/// configurations keep the same group proportions, weights, delays, and
/// expected in-degree by scaling connection probabilities with `100 / N`.
pub fn build_circuit(config: &CircuitConfig) -> Result<Circuit, NetworkError> {
    config.validate()?;

    let mut network = Network::new(config.dt_ms, 64)?;
    network.set_learning_enabled(config.plasticity);

    let sensory_count = ((config.neurons * 12 + 50) / 100).max(1);
    let inhibitory_count = ((config.neurons * 25 + 50) / 100).max(1);
    if sensory_count + inhibitory_count >= config.neurons {
        return Err(NetworkError::InvalidProjection(
            "not enough neurons left for the local group",
        ));
    }
    let local_count = config.neurons - sensory_count - inhibitory_count;

    let excitatory = NeuronParams::default();
    let inhibitory = NeuronParams::fast_inhibitory();

    let sensory =
        network.add_group("sensory", sensory_count, NeuronKind::Excitatory, excitatory)?;
    let local = network.add_group("local", local_count, NeuronKind::Excitatory, excitatory)?;
    let inter = network.add_group(
        "inhibitory",
        inhibitory_count,
        NeuronKind::Inhibitory,
        inhibitory,
    )?;

    let sensory_neurons = network
        .group(sensory)
        .expect("just added")
        .range()
        .collect::<Vec<_>>();
    let local_neurons = network
        .group(local)
        .expect("just added")
        .range()
        .collect::<Vec<_>>();
    let inhibitory_neurons = network
        .group(inter)
        .expect("just added")
        .range()
        .collect::<Vec<_>>();

    // Scale probabilities inversely with the reference size so expected
    // in-degrees stay comparable.
    let scale = (100.0 / config.neurons as f32).min(1.0);
    let mut rng = Rng::new(config.seed);
    let mut projections = Vec::with_capacity(7);

    let mut wire = |name: &'static str,
                    pre: GroupId,
                    post: GroupId,
                    probability: f32,
                    weight_mean: f32,
                    weight_jitter: f32,
                    delay_min_steps: u16,
                    delay_max_steps: u16|
     -> Result<(), NetworkError> {
        let synapses = network.connect_random(
            pre,
            post,
            RandomProjection {
                probability,
                weight_mean,
                weight_jitter,
                delay_min_steps,
                delay_max_steps,
            },
            &mut rng,
        )?;
        projections.push(ProjectionReport { name, synapses });
        Ok(())
    };

    wire(
        "sensory -> local",
        sensory,
        local,
        0.35 * scale,
        8.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "sensory -> inhibitory",
        sensory,
        inter,
        0.25 * scale,
        8.0,
        2.0,
        1,
        6,
    )?;
    wire("local -> local", local, local, 0.18 * scale, 6.0, 1.5, 1, 8)?;
    wire(
        "local -> sensory (feedback)",
        local,
        sensory,
        0.05 * scale,
        4.0,
        1.0,
        1,
        8,
    )?;
    wire(
        "local -> inhibitory",
        local,
        inter,
        0.30 * scale,
        8.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "inhibitory -> local",
        inter,
        local,
        0.32 * scale,
        28.0,
        6.0,
        1,
        4,
    )?;
    wire(
        "inhibitory -> inhibitory",
        inter,
        inter,
        0.08 * scale,
        16.0,
        4.0,
        1,
        4,
    )?;

    network.finalize();

    let background_draws = local_neurons.len().div_ceil(21).max(1);

    Ok(Circuit {
        network,
        groups: CircuitGroups {
            sensory,
            local,
            inhibitory: inter,
        },
        sensory_neurons,
        local_neurons,
        inhibitory_neurons,
        projections,
        drive: DriveConfig::default(),
        background_draws,
    })
}

/// Convenience check used by tests and reports: every synapse's kind matches
/// its presynaptic neuron.
pub fn circuit_is_consistent(circuit: &Circuit) -> bool {
    circuit.network.synapses().iter().all(|synapse| {
        let kind = circuit
            .network
            .neuron_kind(synapse.pre as usize)
            .map(SynapseKind::from_neuron);
        kind == Some(synapse.kind) && synapse.pre != synapse.post
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_proportions_scale_as_expected() {
        for neurons in [100, 1_000, 10_000] {
            let circuit = build_circuit(&CircuitConfig::new(neurons)).unwrap();
            assert_eq!(circuit.neurons(), neurons);
            assert_eq!(
                circuit.sensory_neurons.len()
                    + circuit.local_neurons.len()
                    + circuit.inhibitory_neurons.len(),
                neurons
            );
            let sensory_fraction = circuit.sensory_neurons.len() as f32 / neurons as f32;
            let inhibitory_fraction = circuit.inhibitory_neurons.len() as f32 / neurons as f32;
            assert!((sensory_fraction - 0.12).abs() < 0.01);
            assert!((inhibitory_fraction - 0.25).abs() < 0.01);
        }
    }

    #[test]
    fn same_seed_builds_the_same_circuit() {
        let a = build_circuit(&CircuitConfig::new(1_000)).unwrap();
        let b = build_circuit(&CircuitConfig::new(1_000)).unwrap();
        assert_eq!(a.synapses(), b.synapses());
        assert_eq!(a.network.synapses(), b.network.synapses());
    }

    #[test]
    fn circuit_wiring_is_consistent() {
        let circuit = build_circuit(&CircuitConfig::new(1_000)).unwrap();
        assert!(circuit.synapses() > 0);
        assert!(circuit_is_consistent(&circuit));
        let total: usize = circuit.projections.iter().map(|p| p.synapses).sum();
        assert_eq!(total, circuit.synapses());
    }

    #[test]
    fn probabilities_keep_expected_in_degree_bounded() {
        let small = build_circuit(&CircuitConfig::new(100)).unwrap();
        let large = build_circuit(&CircuitConfig::new(1_000)).unwrap();
        let small_per_neuron = small.synapses() as f32 / small.neurons() as f32;
        let large_per_neuron = large.synapses() as f32 / large.neurons() as f32;
        assert!((small_per_neuron - large_per_neuron).abs() < 5.0);
    }

    #[test]
    fn stimulus_window_is_half_open() {
        assert!(!Circuit::stimulus_active(STIM_START_MS - 0.001));
        assert!(Circuit::stimulus_active(STIM_START_MS));
        assert!(Circuit::stimulus_active(STIM_END_MS - 0.001));
        assert!(!Circuit::stimulus_active(STIM_END_MS));
    }

    #[test]
    fn drive_injects_tonic_current_into_every_group() {
        let mut circuit = build_circuit(&CircuitConfig::new(100)).unwrap();
        let mut rng = Rng::new(7);
        circuit.drive(&mut rng, false).unwrap();
        for neuron in [
            circuit.sensory_neurons[0],
            circuit.local_neurons[0],
            circuit.inhibitory_neurons[0],
        ] {
            assert!(circuit.network.external_current(neuron).unwrap() > 0.0);
        }
    }

    #[test]
    fn invalid_sizes_are_rejected() {
        assert!(build_circuit(&CircuitConfig::new(4)).is_err());
    }
}

//! Integration tests for the LIF neurons, synapses, delays, and STDP.
//!
//! These tests use only the public API; they are the executable specification
//! for phase 1's neural behaviour.

use desktop_fly::{
    Network, NeuronKind, NeuronParams, RandomProjection, Rng, StdpParams, SynapseKind,
};

const DT: f32 = 0.1;

fn two_excitatory_neurons() -> Network {
    let mut net = Network::new(DT, 16).unwrap();
    net.add_group("e", 2, NeuronKind::Excitatory, NeuronParams::default())
        .unwrap();
    net
}

/// Inject current until the neuron spikes. Returns the step on which the spike
/// was observed.
fn force_spike(net: &mut Network, neuron: usize) -> u64 {
    for _ in 0..500 {
        net.add_external_current(neuron, 500.0).unwrap();
        let step = net.step_count();
        net.step();
        if net.last_spikes().contains(&(neuron as u32)) {
            return step;
        }
    }
    panic!("neuron {neuron} did not spike");
}

#[test]
fn lif_integrates_subthreshold_current() {
    let mut net = Network::new(DT, 8).unwrap();
    net.add_group("e", 1, NeuronKind::Excitatory, NeuronParams::default())
        .unwrap();

    net.add_external_current(0, 10.0).unwrap();
    let report = net.step();

    assert_eq!(report.spikes, 0);
    let v = net.neuron_voltage(0).unwrap();
    // dV = dt / tau_m * (I - (V - V_rest)) = 0.1 / 20 * 10 = 0.05 mV.
    assert!((v - (-64.95)).abs() < 1e-4, "unexpected voltage {v}");
    assert_eq!(net.external_current(0), Some(0.0));
}

#[test]
fn lif_fires_resets_and_respects_refractory_period() {
    let mut net = two_excitatory_neurons();
    force_spike(&mut net, 0);

    assert_eq!(net.neuron_spike_count(0), Some(1));
    assert!((net.neuron_voltage(0).unwrap() - (-68.0)).abs() < 1e-6);
    assert!(net.refractory_remaining(0).unwrap() > 0.0);

    // Even with a huge drive, the absolute refractory period blocks spikes.
    for _ in 0..5 {
        net.add_external_current(0, 500.0).unwrap();
        net.step();
    }
    assert_eq!(net.neuron_spike_count(0), Some(1));

    // Once the refractory period has passed, the same drive fires again.
    for _ in 0..40 {
        net.add_external_current(0, 500.0).unwrap();
        net.step();
    }
    assert!(net.neuron_spike_count(0).unwrap() > 1);
}

#[test]
fn synaptic_current_decays_exponentially() {
    let mut net = two_excitatory_neurons();
    net.add_synapse(0, 1, 4.0, SynapseKind::Excitatory, 1)
        .unwrap();
    force_spike(&mut net, 0);

    net.step();
    let first = net.synaptic_current(1).unwrap();
    assert!(first > 0.0);

    net.step();
    let second = net.synaptic_current(1).unwrap();
    let expected = first * (-DT / NeuronParams::default().tau_syn).exp();
    assert!((second - expected).abs() < 1e-6);
}

#[test]
fn delayed_synapse_arrives_after_the_configured_number_of_steps() {
    let mut net = two_excitatory_neurons();
    net.add_synapse(0, 1, 2.0, SynapseKind::Excitatory, 3)
        .unwrap();
    force_spike(&mut net, 0);

    // The spike happened on the previous step; a 3-step delay must remain
    // silent for two more steps and arrive on the third.
    assert_eq!(net.synaptic_current(1), Some(0.0));
    net.step();
    assert_eq!(net.synaptic_current(1), Some(0.0));
    net.step();
    assert_eq!(net.synaptic_current(1), Some(0.0));
    net.step();
    assert!(net.synaptic_current(1).unwrap() > 0.0);
}

fn current_after_one_presynaptic_spike(kind: NeuronKind, weight: f32) -> f32 {
    let mut net = Network::new(DT, 8).unwrap();
    net.add_group("pre", 1, kind, NeuronParams::default())
        .unwrap();
    net.add_group("target", 1, NeuronKind::Excitatory, NeuronParams::default())
        .unwrap();
    let synapse_kind = SynapseKind::from_neuron(kind);
    net.add_synapse(0, 1, weight, synapse_kind, 1).unwrap();

    force_spike(&mut net, 0);
    net.step();
    net.synaptic_current(1).unwrap()
}

#[test]
fn excitatory_and_inhibitory_synapses_push_in_opposite_directions() {
    let excitatory = current_after_one_presynaptic_spike(NeuronKind::Excitatory, 4.0);
    let inhibitory = current_after_one_presynaptic_spike(NeuronKind::Inhibitory, 4.0);
    assert!(excitatory > 0.0);
    assert!(inhibitory < 0.0);
    assert!((excitatory + inhibitory).abs() < 1e-6);
}

#[test]
fn stdp_potentiates_a_pre_before_post_pair() {
    let mut net = two_excitatory_neurons();
    net.add_synapse(0, 1, 2.0, SynapseKind::Excitatory, 1)
        .unwrap();
    let before = net.synapse(0).unwrap().weight;

    force_spike(&mut net, 0);
    net.step();
    force_spike(&mut net, 1);

    let after = net.synapse(0).unwrap().weight;
    assert!(after > before, "weight did not grow: {before} -> {after}");
    assert!(net.learning_stats().potentiation_updates > 0);
}

#[test]
fn stdp_depresses_a_post_before_pre_pair() {
    let mut net = two_excitatory_neurons();
    net.add_synapse(0, 1, 2.0, SynapseKind::Excitatory, 1)
        .unwrap();
    let before = net.synapse(0).unwrap().weight;

    force_spike(&mut net, 1);
    net.step();
    force_spike(&mut net, 0);

    let after = net.synapse(0).unwrap().weight;
    assert!(after < before, "weight did not shrink: {before} -> {after}");
    assert!(net.learning_stats().depression_updates > 0);
}

#[test]
fn stdp_clamps_weights_at_the_upper_bound() {
    let mut net = two_excitatory_neurons();
    net.add_synapse(0, 1, 2.0, SynapseKind::Excitatory, 1)
        .unwrap();

    let stdp = StdpParams {
        a_plus: 100.0,
        w_max_excitatory: 2.5,
        ..StdpParams::default()
    };
    net.set_stdp_params(stdp).unwrap();

    force_spike(&mut net, 0);
    net.step();
    force_spike(&mut net, 1);

    assert_eq!(net.synapse(0).unwrap().weight, 2.5);
    assert!(net.learning_stats().clamped_updates > 0);
}

#[test]
fn disabling_learning_freezes_weights() {
    let mut net = two_excitatory_neurons();
    net.add_synapse(0, 1, 2.0, SynapseKind::Excitatory, 1)
        .unwrap();
    let before = net.synapse(0).unwrap().weight;
    net.set_learning_enabled(false);

    force_spike(&mut net, 0);
    net.step();
    force_spike(&mut net, 1);

    assert_eq!(net.synapse(0).unwrap().weight, before);
    assert_eq!(net.learning_stats().total_updates(), 0);
}

#[test]
fn csr_degrees_match_the_wiring() {
    let mut net = Network::new(DT, 8).unwrap();
    net.add_group("e", 3, NeuronKind::Excitatory, NeuronParams::default())
        .unwrap();
    net.add_synapse(0, 1, 1.0, SynapseKind::Excitatory, 1)
        .unwrap();
    net.add_synapse(0, 2, 1.0, SynapseKind::Excitatory, 1)
        .unwrap();
    net.add_synapse(1, 2, 1.0, SynapseKind::Excitatory, 1)
        .unwrap();
    net.finalize();

    assert_eq!(net.outgoing_degree(0), Some(2));
    assert_eq!(net.outgoing_degree(1), Some(1));
    assert_eq!(net.outgoing_degree(2), Some(0));
    assert_eq!(net.incoming_degree(2), Some(2));
    assert_eq!(net.incoming_degree(0), Some(0));
}

#[test]
fn random_wiring_is_reproducible_for_a_seed() {
    let build = |seed: u64| {
        let mut net = Network::new(DT, 16).unwrap();
        let e = net
            .add_group("e", 10, NeuronKind::Excitatory, NeuronParams::default())
            .unwrap();
        let i = net
            .add_group(
                "i",
                4,
                NeuronKind::Inhibitory,
                NeuronParams::fast_inhibitory(),
            )
            .unwrap();
        let mut rng = Rng::new(seed);
        net.connect_random(
            e,
            e,
            RandomProjection {
                probability: 0.4,
                weight_mean: 3.0,
                weight_jitter: 1.0,
                delay_min_steps: 1,
                delay_max_steps: 4,
            },
            &mut rng,
        )
        .unwrap();
        net.connect_random(e, i, RandomProjection::uniform(0.5, 3.0, 1, 3), &mut rng)
            .unwrap();
        net
    };

    let a = build(99);
    let b = build(99);
    let c = build(100);

    assert_eq!(a.synapses(), b.synapses());
    assert_ne!(a.synapses(), c.synapses());
    assert!(a.synapse_count() > 0);
}

#[test]
fn invalid_wiring_is_rejected() {
    let mut net = two_excitatory_neurons();

    assert!(net
        .add_synapse(0, 0, 1.0, SynapseKind::Excitatory, 1)
        .is_err());
    assert!(net
        .add_synapse(0, 1, -1.0, SynapseKind::Excitatory, 1)
        .is_err());
    assert!(net
        .add_synapse(0, 1, 1.0, SynapseKind::Excitatory, 0)
        .is_err());
    assert!(net
        .add_synapse(0, 1, 1.0, SynapseKind::Excitatory, 99)
        .is_err());
    assert!(net
        .add_synapse(0, 1, 1.0, SynapseKind::Inhibitory, 1)
        .is_err());

    assert!(net.add_external_current(2, 1.0).is_err());
    assert!(net.add_external_current(0, f32::NAN).is_err());
}

#[test]
fn external_current_only_lasts_one_step() {
    let mut net = two_excitatory_neurons();
    net.add_external_current(0, 5.0).unwrap();
    net.step();
    assert_eq!(net.external_current(0), Some(0.0));
    net.step();
    assert_eq!(net.external_current(0), Some(0.0));
}

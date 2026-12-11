//! Read-only inspection helpers for the circuit.
//!
//! These types are deliberately independent of any UI. The phase 1 terminal
//! demo uses them now; a future egui dashboard can consume the same snapshots
//! without touching the simulation.
//!
//! Everything here is derived state: no network mutation, no learning, no
//! scripted interpretation.

use crate::brain::{GroupId, Network, NeuronKind};

/// Snapshot of one neuron group.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupSnapshot {
    /// Group id.
    pub id: GroupId,
    /// Group name.
    pub name: String,
    /// Transmitter type.
    pub kind: NeuronKind,
    /// Number of neurons.
    pub neurons: usize,
    /// Total spikes since the network was created.
    pub spikes: u64,
    /// Mean firing rate over the supplied duration, in Hz.
    pub rate_hz: f64,
    /// Neurons that emitted at least one spike.
    pub active_neurons: usize,
    /// Mean membrane potential at the snapshot time, in mV.
    pub mean_voltage_mv: f64,
    /// Mean outgoing weight magnitude, or 0 when the group has no outgoing
    /// synapses.
    pub mean_outgoing_weight: f64,
}

/// Build per-group snapshots.
///
/// `duration_s` should be the simulated duration over which rates are wanted.
/// If it is zero, rates are returned as zero.
pub fn group_snapshots(net: &Network, duration_s: f64) -> Vec<GroupSnapshot> {
    let neuron_group = neuron_group_map(net);
    let mut outgoing_sum = vec![0.0f64; net.groups().len()];
    let mut outgoing_count = vec![0usize; net.groups().len()];

    for synapse in net.synapses() {
        let group = neuron_group[synapse.pre as usize];
        outgoing_sum[group] += f64::from(synapse.weight);
        outgoing_count[group] += 1;
    }

    net.groups()
        .iter()
        .enumerate()
        .map(|(id, group)| {
            let mut spikes = 0u64;
            let mut active = 0usize;
            let mut voltage_sum = 0.0f64;
            for neuron in group.range() {
                let count = u64::from(net.neuron_spike_count(neuron).unwrap_or(0));
                spikes += count;
                if count > 0 {
                    active += 1;
                }
                voltage_sum += f64::from(net.neuron_voltage(neuron).unwrap_or(0.0));
            }
            let rate_hz = if duration_s > 0.0 {
                spikes as f64 / (group.len() as f64 * duration_s)
            } else {
                0.0
            };
            let mean_outgoing_weight = if outgoing_count[id] > 0 {
                outgoing_sum[id] / outgoing_count[id] as f64
            } else {
                0.0
            };
            GroupSnapshot {
                id,
                name: group.name.clone(),
                kind: group.kind,
                neurons: group.len(),
                spikes,
                rate_hz,
                active_neurons: active,
                mean_voltage_mv: voltage_sum / group.len() as f64,
                mean_outgoing_weight,
            }
        })
        .collect()
}

/// Group-to-group synapse counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectivitySummary {
    /// Group names in matrix order.
    pub names: Vec<String>,
    /// `matrix[pre][post]` synapse counts.
    pub matrix: Vec<Vec<usize>>,
    /// Number of excitatory synapses.
    pub excitatory: usize,
    /// Number of inhibitory synapses.
    pub inhibitory: usize,
}

impl ConnectivitySummary {
    /// Total number of synapses represented by the matrix.
    pub fn total(&self) -> usize {
        self.matrix.iter().flatten().sum()
    }
}

/// Compute the group-to-group connectivity matrix.
pub fn connectivity_summary(net: &Network) -> ConnectivitySummary {
    let neuron_group = neuron_group_map(net);
    let groups = net.groups().len();
    let mut matrix = vec![vec![0usize; groups]; groups];
    let mut excitatory = 0usize;
    let mut inhibitory = 0usize;

    for synapse in net.synapses() {
        let pre = neuron_group[synapse.pre as usize];
        let post = neuron_group[synapse.post as usize];
        matrix[pre][post] += 1;
        match synapse.kind {
            crate::brain::SynapseKind::Excitatory => excitatory += 1,
            crate::brain::SynapseKind::Inhibitory => inhibitory += 1,
        }
    }

    ConnectivitySummary {
        names: net.groups().iter().map(|g| g.name.clone()).collect(),
        matrix,
        excitatory,
        inhibitory,
    }
}

/// Summary of weight magnitudes, split by transmitter type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeightSummary {
    /// Total synapse count.
    pub count: usize,
    /// Smallest magnitude.
    pub min: f32,
    /// Largest magnitude.
    pub max: f32,
    /// Mean magnitude over all synapses.
    pub mean: f32,
    /// Number of excitatory synapses.
    pub excitatory_count: usize,
    /// Number of inhibitory synapses.
    pub inhibitory_count: usize,
    /// Mean excitatory magnitude.
    pub excitatory_mean: f32,
    /// Mean inhibitory magnitude.
    pub inhibitory_mean: f32,
}

/// Compute a weight summary in one pass.
pub fn weight_summary(net: &Network) -> WeightSummary {
    if net.synapses().is_empty() {
        return WeightSummary {
            count: 0,
            min: 0.0,
            max: 0.0,
            mean: 0.0,
            excitatory_count: 0,
            inhibitory_count: 0,
            excitatory_mean: 0.0,
            inhibitory_mean: 0.0,
        };
    }

    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    let mut total = 0.0f32;
    let mut excitatory_count = 0usize;
    let mut inhibitory_count = 0usize;
    let mut excitatory_total = 0.0f32;
    let mut inhibitory_total = 0.0f32;

    for synapse in net.synapses() {
        min = min.min(synapse.weight);
        max = max.max(synapse.weight);
        total += synapse.weight;
        match synapse.kind {
            crate::brain::SynapseKind::Excitatory => {
                excitatory_count += 1;
                excitatory_total += synapse.weight;
            }
            crate::brain::SynapseKind::Inhibitory => {
                inhibitory_count += 1;
                inhibitory_total += synapse.weight;
            }
        }
    }

    let count = net.synapses().len();
    WeightSummary {
        count,
        min,
        max,
        mean: total / count as f32,
        excitatory_count,
        inhibitory_count,
        excitatory_mean: if excitatory_count > 0 {
            excitatory_total / excitatory_count as f32
        } else {
            0.0
        },
        inhibitory_mean: if inhibitory_count > 0 {
            inhibitory_total / inhibitory_count as f32
        } else {
            0.0
        },
    }
}

/// Per-group spike counts binned over time.
///
/// This is intentionally small and allocation-free during recording. The
/// dashboard can use the same structure later.
#[derive(Clone, Debug)]
pub struct ActivityTrace {
    bin_ms: f64,
    bins: usize,
    group_names: Vec<String>,
    neuron_group: Vec<usize>,
    counts: Vec<u64>,
    totals: Vec<u64>,
    total_spikes: u64,
}

impl ActivityTrace {
    /// Create a trace with `bins` time bins of `bin_ms` milliseconds each.
    ///
    /// # Panics
    ///
    /// Panics if `bins` is zero or `bin_ms` is not positive and finite.
    pub fn new(net: &Network, bin_ms: f64, bins: usize) -> Self {
        assert!(bins > 0, "a trace needs at least one bin");
        assert!(
            bin_ms > 0.0 && bin_ms.is_finite(),
            "bin_ms must be positive"
        );
        let group_names = net.groups().iter().map(|g| g.name.clone()).collect();
        Self {
            bin_ms,
            bins,
            group_names,
            neuron_group: neuron_group_map(net),
            counts: vec![0u64; net.groups().len() * bins],
            totals: vec![0u64; net.groups().len()],
            total_spikes: 0,
        }
    }

    /// Record the most recent spike step. Call once per simulation step.
    pub fn record(&mut self, net: &Network, time_ms: f64) {
        let bin = ((time_ms / self.bin_ms) as usize).min(self.bins - 1);
        for &spike in net.last_spikes() {
            let group = self.neuron_group[spike as usize];
            self.counts[group * self.bins + bin] += 1;
            self.totals[group] += 1;
            self.total_spikes += 1;
        }
    }

    /// Number of time bins.
    pub fn bins(&self) -> usize {
        self.bins
    }

    /// Width of one bin in ms.
    pub fn bin_ms(&self) -> f64 {
        self.bin_ms
    }

    /// Group names in group-id order.
    pub fn group_names(&self) -> &[String] {
        &self.group_names
    }

    /// Total spikes for a group.
    pub fn group_total(&self, group: usize) -> u64 {
        self.totals[group]
    }

    /// Total spikes across all groups.
    pub fn total(&self) -> u64 {
        self.total_spikes
    }

    /// Spikes in one group and bin.
    pub fn group_bin(&self, group: usize, bin: usize) -> u64 {
        self.counts[group * self.bins + bin]
    }

    /// Total spikes in one bin across all groups.
    pub fn total_bin(&self, bin: usize) -> u64 {
        (0..self.totals.len())
            .map(|group| self.counts[group * self.bins + bin])
            .sum()
    }
}

fn neuron_group_map(net: &Network) -> Vec<usize> {
    let mut map = vec![usize::MAX; net.neurons()];
    for (id, group) in net.groups().iter().enumerate() {
        for neuron in group.range() {
            map[neuron] = id;
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::{NeuronParams, SynapseKind};

    fn small_network() -> Network {
        let mut net = Network::new(0.25, 16).unwrap();
        net.add_group("e", 4, NeuronKind::Excitatory, NeuronParams::default())
            .unwrap();
        net.add_group(
            "i",
            2,
            NeuronKind::Inhibitory,
            NeuronParams::fast_inhibitory(),
        )
        .unwrap();
        net.add_synapse(0, 1, 4.0, SynapseKind::Excitatory, 1)
            .unwrap();
        net.add_synapse(0, 2, 2.0, SynapseKind::Excitatory, 2)
            .unwrap();
        net.add_synapse(4, 0, 10.0, SynapseKind::Inhibitory, 1)
            .unwrap();
        net
    }

    #[test]
    fn connectivity_matrix_matches_synapses() {
        let net = small_network();
        let summary = connectivity_summary(&net);
        assert_eq!(summary.total(), net.synapse_count());
        assert_eq!(summary.excitatory + summary.inhibitory, net.synapse_count());
        assert_eq!(summary.matrix[0][0], 2);
        assert_eq!(summary.matrix[1][0], 1);
    }

    #[test]
    fn weight_summary_totals_are_consistent() {
        let net = small_network();
        let summary = weight_summary(&net);
        assert_eq!(summary.count, net.synapse_count());
        assert_eq!(
            summary.excitatory_count + summary.inhibitory_count,
            summary.count
        );
        assert!(summary.min > 0.0);
        assert!(summary.max >= summary.min);
        assert!(summary.mean > 0.0);
    }

    #[test]
    fn group_snapshots_cover_every_neuron() {
        let net = small_network();
        let snapshots = group_snapshots(&net, 1.0);
        assert_eq!(snapshots.len(), 2);
        assert_eq!(snapshots.iter().map(|s| s.neurons).sum::<usize>(), 6);
        assert_eq!(snapshots[0].name, "e");
        assert_eq!(snapshots[1].kind, NeuronKind::Inhibitory);
        assert!(snapshots[0].mean_outgoing_weight > 0.0);
    }

    #[test]
    fn activity_trace_records_spikes_in_the_right_group() {
        let mut net = small_network();
        let mut trace = ActivityTrace::new(&net, 10.0, 20);
        for _ in 0..100 {
            net.add_external_current(0, 500.0).unwrap();
            net.step();
            trace.record(&net, net.time_ms());
            if net.neuron_spike_count(0).unwrap() > 0 {
                break;
            }
        }
        assert!(trace.total() > 0);
        assert_eq!(trace.group_total(0), trace.total());
        assert_eq!(trace.group_total(1), 0);
        assert_eq!(trace.total_bin(0), trace.total());
    }
}

//! Spike-timing-dependent plasticity (STDP).
//!
//! Phase 1 implements a pair-based, exponential-kernel STDP rule. The network
//! keeps one decaying presynaptic trace and one postsynaptic trace per neuron:
//!
//! ```text
//! pre_trace_i  <- pre_trace_i  * exp(-dt / tau_plus)
//! post_trace_j <- post_trace_j * exp(-dt / tau_minus)
//! ```
//!
//! When a neuron spikes, the traces written by *previous* steps are read:
//!
//! * a presynaptic spike depresses every outgoing synapse using the target's
//!   postsynaptic trace (post-before-pre),
//! * a postsynaptic spike potentiates every incoming synapse using the
//!   source's presynaptic trace (pre-before-post).
//!
//! For every outgoing synapse `i -> j` of a spiking neuron `i`:
//!
//! ```text
//! w_ij <- clamp(w_ij - A_minus * post_trace_j * (w_ij / w_max), 0, w_max)
//! ```
//!
//! and for every incoming synapse `i -> j` of a spiking neuron `j`:
//!
//! ```text
//! w_ij <- clamp(w_ij + A_plus * pre_trace_i * (1 - w_ij / w_max), 0, w_max)
//! ```
//!
//! The `w/w_max` and `(1 - w/w_max)` factors are soft bounds: depression
//! vanishes at zero and potentiation vanishes at the ceiling. This keeps
//! weights away from runaway saturation without a global rescaling step.
//! Excitatory and inhibitory synapses have separate ceilings because inhibitory
//! weights must be larger to balance coincidence detection.
//!
//! Traces are incremented *after* all spike updates in a timestep, so spike
//! order within a single step cannot bias learning. The rule only changes the
//! magnitude; the synapse kind is immutable.
//!
//! ## Simplifications
//!
//! * One pair of time constants for all synapses.
//! * No reward modulation, homeostasis, or structural plasticity yet
//!   (phase 5).
//! * Inhibitory synapses use the same magnitude rule as excitatory ones.
//!   Biological inhibitory plasticity is different; this is a documented
//!   simplification, not a claim of realism.
//! * The rule is event-driven but evaluated once per simulation step.

use super::synapse::SynapseKind;

/// Parameters of the pair-based STDP rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StdpParams {
    /// Potentiation increment per unit presynaptic trace.
    pub a_plus: f32,
    /// Depression decrement per unit postsynaptic trace.
    pub a_minus: f32,
    /// Time constant of the presynaptic trace, in ms.
    pub tau_plus_ms: f32,
    /// Time constant of the postsynaptic trace, in ms.
    pub tau_minus_ms: f32,
    /// Upper weight magnitude for excitatory synapses.
    pub w_max_excitatory: f32,
    /// Upper weight magnitude for inhibitory synapses.
    ///
    /// Inhibitory weights are larger in this model because a single IPSP must
    /// counteract several coincident EPSPs. This is a modelling choice, not a
    /// biological constant.
    pub w_max_inhibitory: f32,
}

impl Default for StdpParams {
    fn default() -> Self {
        Self {
            a_plus: 0.01,
            a_minus: 0.012,
            tau_plus_ms: 20.0,
            tau_minus_ms: 20.0,
            w_max_excitatory: 20.0,
            w_max_inhibitory: 60.0,
        }
    }
}

impl StdpParams {
    /// Validate the learning parameters.
    pub fn validate(&self) -> Result<(), &'static str> {
        for value in [self.a_plus, self.a_minus] {
            if !value.is_finite() || value < 0.0 {
                return Err("STDP increments must be finite and non-negative");
            }
        }
        if !self.tau_plus_ms.is_finite() || self.tau_plus_ms <= 0.0 {
            return Err("tau_plus_ms must be positive");
        }
        if !self.tau_minus_ms.is_finite() || self.tau_minus_ms <= 0.0 {
            return Err("tau_minus_ms must be positive");
        }
        if !self.w_max_excitatory.is_finite() || self.w_max_excitatory <= 0.0 {
            return Err("w_max_excitatory must be positive");
        }
        if !self.w_max_inhibitory.is_finite() || self.w_max_inhibitory <= 0.0 {
            return Err("w_max_inhibitory must be positive");
        }
        Ok(())
    }

    /// Weight limit for a synapse kind.
    pub fn weight_limit(&self, kind: SynapseKind) -> f32 {
        match kind {
            SynapseKind::Excitatory => self.w_max_excitatory,
            SynapseKind::Inhibitory => self.w_max_inhibitory,
        }
    }

    /// Clamp a weight magnitude to `[0, limit]`.
    pub fn clamp_weight(&self, weight: f32, limit: f32) -> f32 {
        weight.clamp(0.0, limit)
    }

    /// Weight-dependent LTP increment.
    ///
    /// The factor `(1 - w / limit)` makes potentiation vanish as the weight
    /// approaches its ceiling (soft bound), which prevents runaway synapses.
    pub fn ltp_increment(&self, trace: f32, weight: f32, limit: f32) -> f32 {
        let occupancy = (weight / limit).clamp(0.0, 1.0);
        self.a_plus * trace.max(0.0) * (1.0 - occupancy)
    }

    /// Weight-dependent LTD decrement.
    ///
    /// The factor `w / limit` makes depression vanish near zero, so weights do
    /// not get stuck at exactly zero or fall through the floor.
    pub fn ltd_decrement(&self, trace: f32, weight: f32, limit: f32) -> f32 {
        let occupancy = (weight / limit).clamp(0.0, 1.0);
        self.a_minus * trace.max(0.0) * occupancy
    }
}

/// Exponential decay factor for one simulation step.
pub fn decay_factor(dt_ms: f32, tau_ms: f32) -> f32 {
    (-dt_ms / tau_ms).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_parameters_are_valid() {
        assert!(StdpParams::default().validate().is_ok());
    }

    #[test]
    fn invalid_parameters_are_rejected() {
        assert!(StdpParams {
            a_plus: -1.0,
            ..StdpParams::default()
        }
        .validate()
        .is_err());

        assert!(StdpParams {
            tau_minus_ms: 0.0,
            ..StdpParams::default()
        }
        .validate()
        .is_err());

        assert!(StdpParams {
            w_max_excitatory: 0.0,
            ..StdpParams::default()
        }
        .validate()
        .is_err());

        assert!(StdpParams {
            w_max_inhibitory: -1.0,
            ..StdpParams::default()
        }
        .validate()
        .is_err());
    }

    #[test]
    fn decay_is_one_at_zero_and_smaller_over_time() {
        assert!((decay_factor(0.0, 20.0) - 1.0).abs() < 1e-6);
        assert!((decay_factor(20.0, 20.0) - (-1.0f32).exp()).abs() < 1e-6);
        assert!(decay_factor(1.0, 20.0) < 1.0);
    }

    #[test]
    fn stdp_updates_scale_with_trace_and_saturate() {
        let p = StdpParams::default();
        let limit = p.weight_limit(SynapseKind::Excitatory);
        assert!(p.ltp_increment(2.0, 1.0, limit) > p.ltp_increment(1.0, 1.0, limit));
        assert!(p.ltd_decrement(2.0, 10.0, limit) > p.ltd_decrement(1.0, 10.0, limit));

        // Soft bounds: LTP vanishes at the ceiling, LTD vanishes at zero.
        assert_eq!(p.ltp_increment(1.0, limit, limit), 0.0);
        assert_eq!(p.ltd_decrement(1.0, 0.0, limit), 0.0);
        assert_eq!(p.ltp_increment(-1.0, 1.0, limit), 0.0);
        assert_eq!(p.ltd_decrement(-1.0, 1.0, limit), 0.0);
    }

    #[test]
    fn weights_are_clamped_to_bounds() {
        let p = StdpParams::default();
        let limit = p.weight_limit(SynapseKind::Excitatory);
        assert_eq!(p.clamp_weight(-1.0, limit), 0.0);
        assert_eq!(p.clamp_weight(limit + 5.0, limit), limit);
        assert_eq!(p.clamp_weight(2.0, limit), 2.0);
        assert!(p.weight_limit(SynapseKind::Inhibitory) > limit);
    }
}

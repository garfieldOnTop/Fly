//! Synapse definitions.
//!
//! Synapses are stored as a single packed `Vec<Synapse>` in the network. Each
//! synapse carries a *magnitude* (`weight >= 0`) and an explicit kind. The
//! effective signed weight is `kind.sign() * weight`, which keeps plasticity
//! logic simple and prevents an excitatory connection from silently becoming
//! inhibitory.
//!
//! Transmission is delayed by a whole number of simulation steps. The network
//! converts step delays to milliseconds when reporting.

use super::neuron::NeuronKind;

/// Transmitter effect of a synapse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SynapseKind {
    /// Increases the target's excitatory current.
    Excitatory,
    /// Increases the target's inhibitory current.
    Inhibitory,
}

impl SynapseKind {
    /// Sign of the current delivered to the target.
    pub const fn sign(self) -> f32 {
        match self {
            Self::Excitatory => 1.0,
            Self::Inhibitory => -1.0,
        }
    }

    /// The synapse kind implied by a presynaptic neuron.
    pub const fn from_neuron(kind: NeuronKind) -> Self {
        match kind {
            NeuronKind::Excitatory => Self::Excitatory,
            NeuronKind::Inhibitory => Self::Inhibitory,
        }
    }

    /// Human-readable name used by reports.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Excitatory => "excitatory",
            Self::Inhibitory => "inhibitory",
        }
    }
}

/// A directed, delayed synaptic connection.
///
/// `weight` is a non-negative magnitude in current units (mV). Use
/// [`Synapse::signed_weight`] when delivering current.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Synapse {
    /// Presynaptic neuron index.
    pub pre: u32,
    /// Postsynaptic neuron index.
    pub post: u32,
    /// Non-negative connection magnitude.
    pub weight: f32,
    /// Excitatory or inhibitory effect.
    pub kind: SynapseKind,
    /// Transmission delay in simulation steps (at least 1).
    pub delay_steps: u16,
}

impl Synapse {
    /// Construct and validate a synapse.
    ///
    /// # Errors
    ///
    /// Returns a short reason when the weight is negative or non-finite, the
    /// delay is zero, or the synapse is an autapse.
    pub fn new(
        pre: u32,
        post: u32,
        weight: f32,
        kind: SynapseKind,
        delay_steps: u16,
    ) -> Result<Self, &'static str> {
        if !weight.is_finite() || weight < 0.0 {
            return Err("synapse weight must be finite and non-negative");
        }
        if delay_steps == 0 {
            return Err("synapse delay must be at least one simulation step");
        }
        if pre == post {
            return Err("autapses are not supported in phase 1");
        }
        Ok(Self {
            pre,
            post,
            weight,
            kind,
            delay_steps,
        })
    }

    /// Effective signed weight delivered to the postsynaptic neuron.
    pub fn signed_weight(&self) -> f32 {
        self.kind.sign() * self.weight
    }

    /// Delay in milliseconds for a given simulation timestep.
    pub fn delay_ms(&self, dt_ms: f32) -> f32 {
        f32::from(self.delay_steps) * dt_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_signs_match_neuron_kinds() {
        assert_eq!(
            SynapseKind::from_neuron(NeuronKind::Excitatory),
            SynapseKind::Excitatory
        );
        assert_eq!(
            SynapseKind::from_neuron(NeuronKind::Inhibitory),
            SynapseKind::Inhibitory
        );
        assert_eq!(SynapseKind::Inhibitory.sign() * 5.0, -5.0);
    }

    #[test]
    fn valid_synapse_round_trips() {
        let s = Synapse::new(1, 2, 3.5, SynapseKind::Excitatory, 4).unwrap();
        assert_eq!(s.pre, 1);
        assert_eq!(s.post, 2);
        assert_eq!(s.signed_weight(), 3.5);
        assert!((s.delay_ms(0.25) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn invalid_synapses_are_rejected() {
        assert!(Synapse::new(1, 2, -1.0, SynapseKind::Excitatory, 1).is_err());
        assert!(Synapse::new(1, 2, f32::NAN, SynapseKind::Excitatory, 1).is_err());
        assert!(Synapse::new(1, 2, 1.0, SynapseKind::Excitatory, 0).is_err());
        assert!(Synapse::new(1, 1, 1.0, SynapseKind::Excitatory, 1).is_err());
    }
}

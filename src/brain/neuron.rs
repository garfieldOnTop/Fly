//! Leaky integrate-and-fire neuron definitions.
//!
//! Neurons are never allocated individually. [`crate::brain::network::Network`]
//! stores all per-neuron state in parallel vectors (a structure-of-arrays
//! layout). This module contains the parameter set and the neuron type used by
//! the network and by inspection tools.
//!
//! ## Units
//!
//! * voltage: millivolts (mV)
//! * time: milliseconds (ms)
//! * synaptic and external current: mV (already divided by membrane
//!   resistance, so `R * I` has units of mV)
//!
//! The membrane equation integrated by the network is
//!
//! ```text
//! tau_m * dV/dt = -(V - V_rest) + I_syn + I_ext
//! ```
//!
//! with an explicit Euler step. When `V` reaches `V_threshold`, the neuron
//! emits a spike, resets to `V_reset`, and is held at rest for the refractory
//! period. Synaptic currents decay exponentially with `tau_syn`.

/// Functional type of a neuron.
///
/// A neuron releases one kind of transmitter. The network enforces that every
/// outgoing synapse matches its presynaptic neuron's type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NeuronKind {
    /// Depolarises its targets.
    Excitatory,
    /// Hyperpolarises its targets.
    Inhibitory,
}

impl NeuronKind {
    /// Sign of the effect on a target's membrane potential.
    pub const fn sign(self) -> f32 {
        match self {
            Self::Excitatory => 1.0,
            Self::Inhibitory => -1.0,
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

/// Parameters for a group of leaky integrate-and-fire neurons.
///
/// All fields are configurable so that groups can model different cell types
/// (for example fast inhibitory interneurons and slower excitatory cells).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NeuronParams {
    /// Resting membrane potential in mV.
    pub v_rest: f32,
    /// Membrane potential immediately after a spike, in mV.
    pub v_reset: f32,
    /// Spike threshold in mV.
    pub v_threshold: f32,
    /// Membrane time constant in ms.
    pub tau_m: f32,
    /// Synaptic current time constant in ms.
    pub tau_syn: f32,
    /// Absolute refractory period in ms.
    pub refractory_ms: f32,
    /// Lower clamp for the membrane potential in mV.
    pub v_min: f32,
}

impl Default for NeuronParams {
    fn default() -> Self {
        Self {
            v_rest: -65.0,
            v_reset: -68.0,
            v_threshold: -50.0,
            tau_m: 20.0,
            tau_syn: 5.0,
            refractory_ms: 2.0,
            v_min: -90.0,
        }
    }
}

impl NeuronParams {
    /// A faster-spiking inhibitory interneuron parameter set.
    pub fn fast_inhibitory() -> Self {
        Self {
            v_rest: -65.0,
            v_reset: -68.0,
            v_threshold: -52.0,
            tau_m: 10.0,
            tau_syn: 3.0,
            refractory_ms: 1.0,
            v_min: -90.0,
        }
    }

    /// Check that the parameters define a usable LIF neuron.
    pub fn validate(&self) -> Result<(), &'static str> {
        for (name, value) in [
            ("v_rest", self.v_rest),
            ("v_reset", self.v_reset),
            ("v_threshold", self.v_threshold),
            ("tau_m", self.tau_m),
            ("tau_syn", self.tau_syn),
            ("refractory_ms", self.refractory_ms),
            ("v_min", self.v_min),
        ] {
            if !value.is_finite() {
                return Err(match name {
                    "v_rest" => "v_rest must be finite",
                    "v_reset" => "v_reset must be finite",
                    "v_threshold" => "v_threshold must be finite",
                    "tau_m" => "tau_m must be finite",
                    "tau_syn" => "tau_syn must be finite",
                    "refractory_ms" => "refractory_ms must be finite",
                    _ => "v_min must be finite",
                });
            }
        }
        if self.tau_m <= 0.0 {
            return Err("tau_m must be positive");
        }
        if self.tau_syn <= 0.0 {
            return Err("tau_syn must be positive");
        }
        if self.refractory_ms < 0.0 {
            return Err("refractory_ms must be non-negative");
        }
        if self.v_threshold <= self.v_rest {
            return Err("v_threshold must be above v_rest");
        }
        if self.v_reset > self.v_threshold {
            return Err("v_reset must not be above v_threshold");
        }
        if self.v_min > self.v_reset {
            return Err("v_min must not be above v_reset");
        }
        Ok(())
    }

    /// Current (in mV) that holds the membrane exactly at threshold in steady
    /// state. Useful for calibrating external stimulation.
    pub fn rheobase_current(&self) -> f32 {
        self.v_threshold - self.v_rest
    }

    /// Peak depolarisation produced by a single decaying current pulse (for
    /// example one synaptic event or receptor kick) of `weight` mV, assuming
    /// the target starts at rest and nothing else is injected.
    ///
    /// The current decays as `w * exp(-t / tau_syn)` while the membrane leaks
    /// with `tau_m`; the peak is therefore lower than the naive
    /// `w * tau_syn / tau_m` approximation.
    pub fn peak_psp_mv(&self, weight: f32) -> f32 {
        let weight = weight.abs();
        let (tm, ts) = (self.tau_m, self.tau_syn);
        if (tm - ts).abs() < 1e-6 {
            weight * (-1.0f32).exp()
        } else {
            let peak_time = (tm * ts / (tm - ts)) * (tm / ts).ln();
            let amplitude = weight * ts / (tm - ts);
            amplitude * ((-peak_time / tm).exp() - (-peak_time / ts).exp())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        assert!(NeuronParams::default().validate().is_ok());
        assert!(NeuronParams::fast_inhibitory().validate().is_ok());
    }

    #[test]
    fn invalid_parameters_are_rejected() {
        assert!(NeuronParams {
            tau_m: 0.0,
            ..NeuronParams::default()
        }
        .validate()
        .is_err());

        assert!(NeuronParams {
            v_threshold: NeuronParams::default().v_rest,
            ..NeuronParams::default()
        }
        .validate()
        .is_err());

        assert!(NeuronParams {
            refractory_ms: -1.0,
            ..NeuronParams::default()
        }
        .validate()
        .is_err());

        assert!(NeuronParams {
            v_min: 0.0,
            ..NeuronParams::default()
        }
        .validate()
        .is_err());
    }

    #[test]
    fn rheobase_is_the_gap_to_threshold() {
        let p = NeuronParams::default();
        assert!((p.rheobase_current() - 15.0).abs() < 1e-6);
    }

    #[test]
    fn peak_psp_uses_both_time_constants() {
        let p = NeuronParams::default();
        // For tau_m = 20 ms and tau_syn = 5 ms the exact peak is ~0.158 * w,
        // not the naive 0.25 * w.
        let peak = p.peak_psp_mv(4.0);
        assert!((peak - 0.6301).abs() < 1e-3, "peak was {peak}");
        assert!(peak < 4.0 * p.tau_syn / p.tau_m);
    }

    #[test]
    fn peak_psp_handles_equal_time_constants() {
        let mut p = NeuronParams::default();
        p.tau_syn = p.tau_m;
        let peak = p.peak_psp_mv(10.0);
        assert!((peak - 10.0 / std::f32::consts::E).abs() < 1e-4);
    }

    #[test]
    fn neuron_kind_signs_are_opposite() {
        assert_eq!(NeuronKind::Excitatory.sign(), 1.0);
        assert_eq!(NeuronKind::Inhibitory.sign(), -1.0);
    }
}

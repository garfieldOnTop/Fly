//! Learning configuration and bookkeeping.
//!
//! Phase 1 provides STDP only. The configuration type exists so later phases
//! can add reward modulation, memory traces, and structural plasticity without
//! changing the network's public surface.
//!
//! TODO(phase 5): reward-gated plasticity, spatial/associative memory, and
//! homeostatic regulation. None of these are implemented in phase 1.

use super::plasticity::StdpParams;

/// Which learning rules are active.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LearningConfig {
    /// Master switch for plasticity.
    pub enabled: bool,
    /// Pair-based STDP parameters.
    pub stdp: StdpParams,
}

impl Default for LearningConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            stdp: StdpParams::default(),
        }
    }
}

impl LearningConfig {
    /// Validate the configuration.
    pub fn validate(&self) -> Result<(), &'static str> {
        self.stdp.validate()
    }
}

/// Cumulative counters describing what plasticity has done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LearningStats {
    /// Synapses that received a positive STDP update.
    pub potentiation_updates: u64,
    /// Synapses that received a negative STDP update.
    pub depression_updates: u64,
    /// Updates that hit the upper or lower weight bound.
    pub clamped_updates: u64,
}

impl LearningStats {
    /// Total number of weight updates.
    pub fn total_updates(&self) -> u64 {
        self.potentiation_updates + self.depression_updates
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_learning_is_enabled_and_valid() {
        let c = LearningConfig::default();
        assert!(c.enabled);
        assert!(c.validate().is_ok());
    }

    #[test]
    fn stats_total_adds_both_directions() {
        let stats = LearningStats {
            potentiation_updates: 3,
            depression_updates: 4,
            clamped_updates: 1,
        };
        assert_eq!(stats.total_updates(), 7);
    }
}

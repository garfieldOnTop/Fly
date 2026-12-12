//! Learning configuration and bookkeeping.
//!
//! Phase 1 provides pair-based STDP. Phase 5 adds a reduced reward-modulated
//! three-factor rule: a decaying global reward trace scales excitatory STDP
//! updates. Food and rest raise the trace; the trace gates how strongly
//! coincident pre/post activity changes a weight.
//!
//! This is not a dopamine model, a basal-ganglia model, or a full
//! reinforcement-learning agent. It is deliberately small and documented in
//! `docs/ARCHITECTURE.md`.
//!
//! TODO(phase 5+): homeostatic regulation and structural plasticity. Spatial
//! and associative memory live in [`crate::memory`], not in the network engine.

use super::plasticity::StdpParams;

/// Parameters of the reduced reward-modulated STDP rule.
///
/// The network keeps one scalar reward trace. It decays exponentially and is
/// raised by [`crate::Network::apply_reward`]. During STDP, an excitatory
/// update is multiplied by `(1 + gain * trace)` for potentiation and
/// `(1 + gain * trace)` for depression, using the separate gains below.
/// Inhibitory synapses are left unscaled so the excitation/inhibition balance
/// stays stable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RewardConfig {
    /// Whether reward modulation is active.
    pub enabled: bool,
    /// Time constant of the reward trace, in ms.
    pub tau_ms: f32,
    /// Ceiling of the reward trace.
    pub max_trace: f32,
    /// Extra potentiation per unit of reward trace.
    pub ltp_gain: f32,
    /// Extra depression per unit of reward trace.
    pub ltd_gain: f32,
    /// Reward added per ingested food unit.
    pub food_reward_per_unit: f32,
    /// Reward added per second spent resting.
    pub rest_reward_per_s: f32,
}

impl Default for RewardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            // Long enough to bridge the delay between odour sampling and the
            // meal, short enough not to credit unrelated behaviour.
            tau_ms: 1_000.0,
            max_trace: 1.0,
            ltp_gain: 2.0,
            ltd_gain: 0.5,
            food_reward_per_unit: 2.0,
            rest_reward_per_s: 0.5,
        }
    }
}

impl RewardConfig {
    /// Validate reward dynamics and gains.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.tau_ms.is_finite() || self.tau_ms <= 0.0 {
            return Err("reward tau_ms must be positive");
        }
        if !self.max_trace.is_finite() || self.max_trace <= 0.0 {
            return Err("reward max_trace must be positive");
        }
        for value in [self.ltp_gain, self.ltd_gain] {
            if !value.is_finite() || value < 0.0 {
                return Err("reward gains must be finite and non-negative");
            }
        }
        for value in [self.food_reward_per_unit, self.rest_reward_per_s] {
            if !value.is_finite() || value < 0.0 {
                return Err("reward amounts must be finite and non-negative");
            }
        }
        Ok(())
    }
}

/// Which learning rules are active.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LearningConfig {
    /// Master switch for plasticity.
    pub enabled: bool,
    /// Pair-based STDP parameters.
    pub stdp: StdpParams,
    /// Reward modulation of excitatory STDP.
    pub reward: RewardConfig,
}

impl Default for LearningConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            stdp: StdpParams::default(),
            reward: RewardConfig::default(),
        }
    }
}

impl LearningConfig {
    /// Validate the configuration.
    pub fn validate(&self) -> Result<(), &'static str> {
        self.stdp.validate()?;
        self.reward.validate()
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
    /// Excitatory updates made while a reward trace was active.
    pub rewarded_updates: u64,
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
        assert!(c.reward.enabled);
        assert!(c.validate().is_ok());
    }

    #[test]
    fn invalid_reward_config_is_rejected() {
        let mut reward = RewardConfig::default();
        assert!(reward.validate().is_ok());

        reward.tau_ms = 0.0;
        assert!(reward.validate().is_err());
        reward = RewardConfig::default();
        reward.max_trace = 0.0;
        assert!(reward.validate().is_err());
        reward = RewardConfig::default();
        reward.ltp_gain = -1.0;
        assert!(reward.validate().is_err());
        reward = RewardConfig::default();
        reward.food_reward_per_unit = f32::NAN;
        assert!(reward.validate().is_err());

        let mut c = LearningConfig::default();
        c.reward.tau_ms = f32::NAN;
        assert!(c.validate().is_err());
    }

    #[test]
    fn stats_total_adds_both_directions() {
        let stats = LearningStats {
            potentiation_updates: 3,
            depression_updates: 4,
            clamped_updates: 1,
            rewarded_updates: 2,
        };
        assert_eq!(stats.total_updates(), 7);
        assert_eq!(stats.rewarded_updates, 2);
    }
}

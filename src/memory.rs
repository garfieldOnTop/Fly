//! Phase 5 spatial memory: a remembered food location and its recall.
//!
//! This is a deliberately reduced memory system. It stores one food position
//! and a scalar strength, and it biases the visual receptor pools toward that
//! remembered bearing. It does **not** replay an episode, build a cognitive
//! map, or write a motor command.
//!
//! The design has three parts:
//!
//! 1. **Encoding.** Feeding calls [`SpatialMemoryState::remember`] with the
//!    food position. Repeated meals reinforce and refine the estimate.
//! 2. **Maintenance.** While awake, strength decays slowly. While resting, it
//!    is preserved and consolidated a little, so a memory survives sleep.
//! 3. **Recall.** [`SpatialMemoryState::recall`] turns the remembered bearing
//!    into left/right visual currents. The network then decides what to do with
//!    that input; memory never sets a motor rate or a body velocity.
//!
//! Phase 6 keeps the single remembered position while the organism explores a
//! real world. A multi-site map is later work; phase 7 can persist the memory to
//! disk.

use crate::body::wrap_angle;

/// Angular offset of each remembered-eye response from the bearing, in radians.
const EYE_OFFSET: f32 = 0.45;
/// Width of each remembered-eye response, in radians.
const EYE_SPREAD: f32 = 0.8;

/// Tunable spatial-memory dynamics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialMemoryConfig {
    /// Whether memory encoding and recall are active.
    pub enabled: bool,
    /// Strength assigned the first time food is remembered.
    pub initial_strength: f32,
    /// Strength added by each reinforcement, and position blending rate.
    pub learning_rate: f32,
    /// Strength lost per second while awake.
    pub awake_decay_per_s: f32,
    /// Strength recovered per second while resting.
    pub sleep_consolidation_per_s: f32,
    /// Ceiling on memory strength.
    pub max_strength: f32,
    /// Recall current at full strength, in mV.
    pub recall_gain_mv: f32,
}

impl Default for SpatialMemoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            initial_strength: 0.25,
            learning_rate: 0.15,
            // A memory fades over roughly a minute and a half of awake time.
            awake_decay_per_s: 0.01,
            // Sleep protects and slightly strengthens it.
            sleep_consolidation_per_s: 0.01,
            max_strength: 1.0,
            recall_gain_mv: 50.0,
        }
    }
}

impl SpatialMemoryConfig {
    /// Validate memory dynamics and gains.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.max_strength.is_finite() || self.max_strength <= 0.0 {
            return Err("memory max_strength must be positive");
        }
        if !self.initial_strength.is_finite()
            || self.initial_strength < 0.0
            || self.initial_strength > self.max_strength
        {
            return Err("memory initial_strength must be between 0 and max_strength");
        }
        for value in [
            self.learning_rate,
            self.awake_decay_per_s,
            self.sleep_consolidation_per_s,
            self.recall_gain_mv,
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err("memory rates and gains must be finite and non-negative");
            }
        }
        Ok(())
    }
}

/// Currents injected into the two visual receptor pools by memory recall.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MemoryRecall {
    /// Current for the left visual pool, in mV.
    pub left_mv: f32,
    /// Current for the right visual pool, in mV.
    pub right_mv: f32,
    /// Memory strength used for this recall.
    pub strength: f32,
}

impl MemoryRecall {
    /// Whether recall produced any current.
    pub fn is_active(&self) -> bool {
        self.left_mv > 0.0 || self.right_mv > 0.0
    }
}

/// A remembered food position and its strength.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialMemoryState {
    config: SpatialMemoryConfig,
    position: [f64; 2],
    strength: f32,
}

/// Mutable state of a [`SpatialMemoryState`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialMemorySnapshot {
    /// Remembered position `[x, y]`.
    pub position: [f64; 2],
    /// Current memory strength.
    pub strength: f32,
}

impl SpatialMemoryState {
    /// Create an empty memory.
    ///
    /// # Panics
    ///
    /// Panics if the configuration is invalid.
    pub fn new(config: SpatialMemoryConfig) -> Self {
        assert!(
            config.validate().is_ok(),
            "invalid spatial memory config: {:?}",
            config.validate().err()
        );
        Self {
            config,
            position: [0.0, 0.0],
            strength: 0.0,
        }
    }

    /// Configuration used by this memory.
    pub fn config(&self) -> &SpatialMemoryConfig {
        &self.config
    }

    /// Capture the mutable remembered position and strength.
    pub fn snapshot(&self) -> SpatialMemorySnapshot {
        SpatialMemorySnapshot {
            position: self.position,
            strength: self.strength,
        }
    }

    /// Restore a remembered position and strength.
    ///
    /// # Errors
    ///
    /// Returns a short reason when the snapshot contains a non-finite position
    /// or a strength outside `[0, max_strength]`.
    pub fn restore(&mut self, snapshot: &SpatialMemorySnapshot) -> Result<(), &'static str> {
        if !snapshot.position[0].is_finite() || !snapshot.position[1].is_finite() {
            return Err("memory snapshot position must be finite");
        }
        if !snapshot.strength.is_finite()
            || snapshot.strength < 0.0
            || snapshot.strength > self.config.max_strength + 1e-6
        {
            return Err("memory snapshot strength is out of range");
        }
        self.position = snapshot.position;
        self.strength = snapshot.strength.clamp(0.0, self.config.max_strength);
        Ok(())
    }

    /// Current memory strength in `[0, max_strength]`.
    pub fn strength(&self) -> f32 {
        self.strength
    }

    /// Remembered position, or `None` when the memory has faded.
    pub fn position(&self) -> Option<[f64; 2]> {
        if self.strength > 0.0 {
            Some(self.position)
        } else {
            None
        }
    }

    /// Forget the remembered position.
    pub fn forget(&mut self) {
        self.strength = 0.0;
    }

    /// Encode or reinforce a food position.
    ///
    /// The first encoding stores the position at `initial_strength`. Later
    /// encodings blend toward the new position and add `learning_rate` strength
    /// up to `max_strength`. Returns whether the encoding was accepted.
    pub fn remember(&mut self, position: [f64; 2]) -> bool {
        if !self.config.enabled
            || !position[0].is_finite()
            || !position[1].is_finite()
            || self.config.learning_rate <= 0.0
        {
            return false;
        }

        let boost = self.config.learning_rate;
        if self.strength <= 0.0 {
            self.position = position;
            self.strength = self
                .config
                .initial_strength
                .max(boost)
                .clamp(0.0, self.config.max_strength);
        } else {
            let alpha = f64::from(boost.clamp(0.0, 1.0));
            self.position[0] += alpha * (position[0] - self.position[0]);
            self.position[1] += alpha * (position[1] - self.position[1]);
            self.strength = (self.strength + boost).clamp(0.0, self.config.max_strength);
        }
        true
    }

    /// Advance memory maintenance.
    ///
    /// `resting` is the sleep/rest state that governed the step. Memory decays
    /// only while awake; rest preserves and slowly consolidates it.
    pub fn update(&mut self, dt_s: f32, resting: bool) {
        if !self.config.enabled || !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        // Sleep consolidates an existing memory; it does not invent one.
        if self.strength <= 0.0 {
            self.strength = 0.0;
            return;
        }
        if resting {
            self.strength += self.config.sleep_consolidation_per_s * dt_s;
        } else {
            self.strength -= self.config.awake_decay_per_s * dt_s;
        }
        self.strength = self.strength.clamp(0.0, self.config.max_strength);
    }

    /// Turn the remembered bearing into left/right visual currents.
    ///
    /// `position` and `heading` describe the body. The result is a sensory
    /// input, not a motor command.
    pub fn recall(&self, position: [f64; 2], heading: f32) -> MemoryRecall {
        if !self.config.enabled || self.strength <= 0.0 {
            return MemoryRecall::default();
        }
        if !position[0].is_finite()
            || !position[1].is_finite()
            || !heading.is_finite()
            || !self.position[0].is_finite()
            || !self.position[1].is_finite()
        {
            return MemoryRecall::default();
        }

        let dx = self.position[0] - position[0];
        let dy = self.position[1] - position[1];
        let bearing = dy.atan2(dx) as f32;
        let relative = wrap_angle(bearing - heading);
        let gain = (self.config.recall_gain_mv * self.strength).max(0.0);

        MemoryRecall {
            left_mv: gain * eye_response(relative, EYE_OFFSET),
            right_mv: gain * eye_response(relative, -EYE_OFFSET),
            strength: self.strength,
        }
    }
}

fn eye_response(relative_angle: f32, eye_offset: f32) -> f32 {
    let delta = wrap_angle(relative_angle - eye_offset);
    (-(delta * delta) / (2.0 * EYE_SPREAD * EYE_SPREAD)).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saturated_memory() -> SpatialMemoryState {
        let mut memory = SpatialMemoryState::new(SpatialMemoryConfig::default());
        for _ in 0..20 {
            memory.remember([300.0, 120.0]);
        }
        assert!((memory.strength() - 1.0).abs() < 1e-6);
        memory
    }

    #[test]
    fn default_config_is_valid_and_invalid_configs_are_rejected() {
        assert!(SpatialMemoryConfig::default().validate().is_ok());

        let config = SpatialMemoryConfig {
            max_strength: 0.0,
            ..SpatialMemoryConfig::default()
        };
        assert!(config.validate().is_err());

        let config = SpatialMemoryConfig {
            initial_strength: 2.0,
            ..SpatialMemoryConfig::default()
        };
        assert!(config.validate().is_err());

        let config = SpatialMemoryConfig {
            awake_decay_per_s: -1.0,
            ..SpatialMemoryConfig::default()
        };
        assert!(config.validate().is_err());

        let config = SpatialMemoryConfig {
            recall_gain_mv: f32::NAN,
            ..SpatialMemoryConfig::default()
        };
        assert!(config.validate().is_err());
    }

    #[test]
    fn remembering_stores_reinforces_and_saturates() {
        let mut memory = SpatialMemoryState::new(SpatialMemoryConfig::default());
        assert!(memory.position().is_none());

        assert!(memory.remember([100.0, -50.0]));
        let first = memory.strength();
        assert!(first > 0.0);
        assert_eq!(memory.position(), Some([100.0, -50.0]));

        assert!(memory.remember([120.0, -50.0]));
        assert!(memory.strength() > first);
        // The estimate moves toward the newer sighting, not straight to it.
        let position = memory.position().unwrap();
        assert!(position[0] > 100.0 && position[0] < 120.0);

        for _ in 0..50 {
            memory.remember([120.0, -50.0]);
        }
        assert!((memory.strength() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn awake_decay_reduces_strength_but_sleep_preserves_it() {
        let mut memory = saturated_memory();
        let before = memory.strength();

        for _ in 0..1_000 {
            memory.update(0.01, false);
        }
        let awake = memory.strength();
        assert!(awake < before - 0.05, "awake decay was too weak: {awake}");

        for _ in 0..1_000 {
            memory.update(0.01, true);
        }
        let after_sleep = memory.strength();
        assert!(
            after_sleep >= awake,
            "sleep should preserve or consolidate: {awake} -> {after_sleep}"
        );
        assert!(after_sleep <= 1.0);
    }

    #[test]
    fn memory_fades_completely_and_can_be_forgotten() {
        let mut memory = SpatialMemoryState::new(SpatialMemoryConfig::default());
        memory.remember([10.0, 10.0]);
        for _ in 0..10_000 {
            memory.update(0.1, false);
        }
        assert_eq!(memory.strength(), 0.0);
        assert!(memory.position().is_none());
        assert!(!memory.recall([0.0, 0.0], 0.0).is_active());

        memory.remember([10.0, 10.0]);
        assert!(memory.position().is_some());
        memory.forget();
        assert!(memory.position().is_none());

        // Sleep after forgetting must not fabricate a memory at the origin.
        for _ in 0..1_000 {
            memory.update(0.01, true);
        }
        assert_eq!(memory.strength(), 0.0);
        assert!(memory.position().is_none());
    }

    #[test]
    fn recall_is_lateralised_toward_the_remembered_bearing() {
        let mut left = saturated_memory();
        left.forget();
        for _ in 0..20 {
            left.remember([0.0, 300.0]);
        }
        let recall = left.recall([0.0, 0.0], 0.0);
        assert!(
            recall.left_mv > recall.right_mv,
            "left bearing should favour the left pool: {recall:?}"
        );

        let mut right = saturated_memory();
        right.forget();
        for _ in 0..20 {
            right.remember([0.0, -300.0]);
        }
        let recall = right.recall([0.0, 0.0], 0.0);
        assert!(
            recall.right_mv > recall.left_mv,
            "right bearing should favour the right pool: {recall:?}"
        );

        // Straight ahead excites both eyes roughly equally.
        let mut ahead = saturated_memory();
        ahead.forget();
        for _ in 0..20 {
            ahead.remember([300.0, 0.0]);
        }
        let recall = ahead.recall([0.0, 0.0], 0.0);
        assert!((recall.left_mv - recall.right_mv).abs() < 1e-4);
    }

    #[test]
    fn disabled_memory_does_not_encode_or_recall() {
        let config = SpatialMemoryConfig {
            enabled: false,
            ..SpatialMemoryConfig::default()
        };
        let mut memory = SpatialMemoryState::new(config);
        assert!(!memory.remember([10.0, 10.0]));
        assert!(memory.position().is_none());
        assert!(!memory.recall([0.0, 0.0], 0.0).is_active());
    }
}

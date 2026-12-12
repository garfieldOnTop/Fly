//! Phase 4 survival: hunger, energy, feeding, rest, and metabolism.
//!
//! Survival state is a slow physiological layer around the spiking organism. It
//! never commands the body directly. Instead it modulates receptor gain and the
//! tonic/ambient drive that the network receives, so hunger and fatigue change
//! what the brain works with while movement stays spike-driven.
//!
//! The phase-4 food patch is a single placeholder source at a fixed position.
//! Phase 6 replaces it with a real world with food distribution, depletion, and
//! regrowth.

use crate::senses::SensorFrame;

/// Tunable survival dynamics and modulation strengths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurvivalConfig {
    /// Baseline hunger increase, in hunger units per second.
    pub hunger_rate_per_s: f32,
    /// Additional hunger increase at full activity, per second.
    pub activity_hunger_rate_per_s: f32,
    /// Baseline energy drain while awake, in energy units per second.
    pub energy_drain_per_s: f32,
    /// Additional energy drain at full activity, per second.
    pub activity_energy_drain_per_s: f32,
    /// Energy recovered while resting, in energy units per second.
    pub rest_recovery_per_s: f32,
    /// Energy at or below which the fly enters rest.
    pub rest_enter_energy: f32,
    /// Energy at or above which the fly leaves rest.
    pub rest_exit_energy: f32,
    /// Gut processing rate, in food units per second.
    pub metabolism_per_s: f32,
    /// Energy gained per processed food unit.
    pub energy_per_food_unit: f32,
    /// Hunger relieved per ingested food unit.
    pub hunger_relief_per_food_unit: f32,
    /// Maximum food held in the gut.
    pub max_gut: f32,
    /// Extra odour gain at maximum hunger (1.0 = no extra).
    pub hunger_odour_gain: f32,
    /// Visual gain at zero energy (1.0 = no fatigue effect).
    pub low_energy_vision_gain: f32,
    /// Background gain floor at zero energy (1.0 = no fatigue effect).
    pub energy_background_floor: f32,
    /// Extra background gain at maximum hunger (1.0 = no extra).
    pub hunger_background_gain: f32,
    /// Background gain multiplier while resting.
    pub rest_background_gain: f32,
    /// Hunger at construction.
    pub initial_hunger: f32,
    /// Energy at construction.
    pub initial_energy: f32,
}

impl Default for SurvivalConfig {
    fn default() -> Self {
        Self {
            hunger_rate_per_s: 0.006,
            activity_hunger_rate_per_s: 0.012,
            energy_drain_per_s: 0.003,
            activity_energy_drain_per_s: 0.010,
            rest_recovery_per_s: 0.05,
            rest_enter_energy: 0.25,
            rest_exit_energy: 0.65,
            metabolism_per_s: 0.25,
            energy_per_food_unit: 0.40,
            hunger_relief_per_food_unit: 0.25,
            max_gut: 2.0,
            hunger_odour_gain: 0.70,
            low_energy_vision_gain: 0.55,
            energy_background_floor: 0.60,
            hunger_background_gain: 0.30,
            rest_background_gain: 0.45,
            initial_hunger: 0.35,
            initial_energy: 0.90,
        }
    }
}

impl SurvivalConfig {
    /// Check that rates, thresholds, and gains are usable.
    pub fn validate(&self) -> Result<(), &'static str> {
        for (name, value) in [
            ("hunger_rate_per_s", self.hunger_rate_per_s),
            (
                "activity_hunger_rate_per_s",
                self.activity_hunger_rate_per_s,
            ),
            ("energy_drain_per_s", self.energy_drain_per_s),
            (
                "activity_energy_drain_per_s",
                self.activity_energy_drain_per_s,
            ),
            ("rest_recovery_per_s", self.rest_recovery_per_s),
            ("rest_enter_energy", self.rest_enter_energy),
            ("rest_exit_energy", self.rest_exit_energy),
            ("metabolism_per_s", self.metabolism_per_s),
            ("energy_per_food_unit", self.energy_per_food_unit),
            (
                "hunger_relief_per_food_unit",
                self.hunger_relief_per_food_unit,
            ),
            ("max_gut", self.max_gut),
            ("hunger_odour_gain", self.hunger_odour_gain),
            ("low_energy_vision_gain", self.low_energy_vision_gain),
            ("energy_background_floor", self.energy_background_floor),
            ("hunger_background_gain", self.hunger_background_gain),
            ("rest_background_gain", self.rest_background_gain),
            ("initial_hunger", self.initial_hunger),
            ("initial_energy", self.initial_energy),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(match name {
                    "hunger_rate_per_s" => "hunger_rate_per_s must be finite and non-negative",
                    "activity_hunger_rate_per_s" => {
                        "activity_hunger_rate_per_s must be finite and non-negative"
                    }
                    "energy_drain_per_s" => "energy_drain_per_s must be finite and non-negative",
                    "activity_energy_drain_per_s" => {
                        "activity_energy_drain_per_s must be finite and non-negative"
                    }
                    "rest_recovery_per_s" => "rest_recovery_per_s must be finite and non-negative",
                    "rest_enter_energy" => "rest_enter_energy must be between 0 and 1",
                    "rest_exit_energy" => "rest_exit_energy must be between 0 and 1",
                    "metabolism_per_s" => "metabolism_per_s must be finite and non-negative",
                    "energy_per_food_unit" => {
                        "energy_per_food_unit must be finite and non-negative"
                    }
                    "hunger_relief_per_food_unit" => {
                        "hunger_relief_per_food_unit must be finite and non-negative"
                    }
                    "max_gut" => "max_gut must be finite and positive",
                    "hunger_odour_gain" => "hunger_odour_gain must be finite and non-negative",
                    "low_energy_vision_gain" => "low_energy_vision_gain must be between 0 and 1",
                    "energy_background_floor" => "energy_background_floor must be between 0 and 1",
                    "hunger_background_gain" => {
                        "hunger_background_gain must be finite and non-negative"
                    }
                    "rest_background_gain" => {
                        "rest_background_gain must be finite and non-negative"
                    }
                    "initial_hunger" => "initial_hunger must be between 0 and 1",
                    _ => "initial_energy must be between 0 and 1",
                });
            }
        }
        if self.max_gut <= 0.0 {
            return Err("max_gut must be finite and positive");
        }
        for (name, value) in [
            ("rest_enter_energy", self.rest_enter_energy),
            ("rest_exit_energy", self.rest_exit_energy),
            ("low_energy_vision_gain", self.low_energy_vision_gain),
            ("energy_background_floor", self.energy_background_floor),
            ("initial_hunger", self.initial_hunger),
            ("initial_energy", self.initial_energy),
        ] {
            if value > 1.0 {
                return Err(match name {
                    "rest_enter_energy" => "rest_enter_energy must be between 0 and 1",
                    "rest_exit_energy" => "rest_exit_energy must be between 0 and 1",
                    "low_energy_vision_gain" => "low_energy_vision_gain must be between 0 and 1",
                    "energy_background_floor" => "energy_background_floor must be between 0 and 1",
                    "initial_hunger" => "initial_hunger must be between 0 and 1",
                    _ => "initial_energy must be between 0 and 1",
                });
            }
        }
        if self.rest_enter_energy >= self.rest_exit_energy {
            return Err("rest_enter_energy must be below rest_exit_energy");
        }
        Ok(())
    }
}

/// How survival state modulates the input side of the network.
///
/// These are gains, not commands. They scale receptor sensitivity and the
/// tonic/ambient drive; they never set a motor rate or a body velocity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurvivalModulation {
    /// Multiplier for both visual channels.
    pub vision_gain: f32,
    /// Multiplier for odour.
    pub odour_gain: f32,
    /// Multiplier for touch.
    pub touch_gain: f32,
    /// Multiplier for tonic and ambient drive.
    pub background_gain: f32,
}

impl Default for SurvivalModulation {
    fn default() -> Self {
        Self {
            vision_gain: 1.0,
            odour_gain: 1.0,
            touch_gain: 1.0,
            background_gain: 1.0,
        }
    }
}

impl SurvivalModulation {
    /// Apply the gains to a sensor frame, clamping the result to `[0, 1]`.
    pub fn apply(&self, frame: SensorFrame) -> SensorFrame {
        let frame = frame.clamped();
        SensorFrame {
            vision_left: clamp_unit(frame.vision_left * self.vision_gain),
            vision_right: clamp_unit(frame.vision_right * self.vision_gain),
            odour: clamp_unit(frame.odour * self.odour_gain),
            touch: clamp_unit(frame.touch * self.touch_gain),
        }
    }
}

/// Slow physiological state: hunger, energy, gut contents, and rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurvivalState {
    /// Hunger in `[0, 1]`; 0 is sated and 1 is starving.
    pub hunger: f32,
    /// Energy in `[0, 1]`; 0 is exhausted and 1 is fully rested.
    pub energy: f32,
    /// Food currently in the gut, in food units.
    pub gut: f32,
    /// Whether the fly is in the rest/sleep state.
    pub resting: bool,
    /// Total food ingested, in food units.
    pub food_eaten: f32,
    /// Total time spent resting, in simulated seconds.
    pub rest_time_s: f64,
    config: SurvivalConfig,
}

impl SurvivalState {
    /// Create a state at the configured initial hunger and energy.
    ///
    /// # Panics
    ///
    /// Panics if the configuration is invalid.
    pub fn new(config: SurvivalConfig) -> Self {
        assert!(
            config.validate().is_ok(),
            "invalid survival config: {:?}",
            config.validate().err()
        );
        Self {
            hunger: config.initial_hunger,
            energy: config.initial_energy,
            gut: 0.0,
            resting: false,
            food_eaten: 0.0,
            rest_time_s: 0.0,
            config,
        }
    }

    /// Configuration used by this state.
    pub fn config(&self) -> &SurvivalConfig {
        &self.config
    }

    /// Current input-side modulation.
    pub fn modulation(&self) -> SurvivalModulation {
        let hunger = clamp_unit(self.hunger);
        let energy = clamp_unit(self.energy);
        let vision_gain = self.config.low_energy_vision_gain
            + (1.0 - self.config.low_energy_vision_gain) * energy;
        let odour_gain = 1.0 + self.config.hunger_odour_gain * hunger;
        let energy_gain = self.config.energy_background_floor
            + (1.0 - self.config.energy_background_floor) * energy;
        let mut background_gain = (1.0 + self.config.hunger_background_gain * hunger) * energy_gain;
        if self.resting {
            background_gain *= self.config.rest_background_gain;
        }
        SurvivalModulation {
            vision_gain,
            odour_gain,
            touch_gain: 1.0,
            background_gain,
        }
    }

    /// Advance hunger, energy, gut processing, and rest state.
    ///
    /// `activity` is normalised to `[0, 1]`, where 1 is full-speed movement.
    pub fn update(&mut self, dt_s: f32, activity: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let activity = clamp_unit(activity);

        if self.resting {
            self.energy += self.config.rest_recovery_per_s * dt_s;
            self.rest_time_s += f64::from(dt_s);
        } else {
            self.energy -= (self.config.energy_drain_per_s
                + activity * self.config.activity_energy_drain_per_s)
                * dt_s;
        }

        self.hunger += (self.config.hunger_rate_per_s
            + activity * self.config.activity_hunger_rate_per_s)
            * dt_s;

        // Digestion is deliberately slower than ingestion: food sits in the gut
        // and is converted to usable energy over time.
        let processed = (self.config.metabolism_per_s * dt_s).min(self.gut.max(0.0));
        self.gut -= processed;
        self.energy += processed * self.config.energy_per_food_unit;

        if !self.resting && self.energy <= self.config.rest_enter_energy {
            self.resting = true;
        } else if self.resting && self.energy >= self.config.rest_exit_energy {
            self.resting = false;
        }

        self.hunger = clamp_unit(self.hunger);
        self.energy = clamp_unit(self.energy);
        self.gut = self.gut.clamp(0.0, self.config.max_gut);
    }

    /// Ingest food: relieve hunger and add it to the gut for metabolism.
    ///
    /// Returns the amount actually accepted, which is capped by spare gut
    /// capacity.
    pub fn feed(&mut self, food_units: f32) -> f32 {
        if !food_units.is_finite() || food_units <= 0.0 {
            return 0.0;
        }
        let accepted = food_units.min((self.config.max_gut - self.gut).max(0.0));
        if accepted <= 0.0 {
            return 0.0;
        }
        self.gut += accepted;
        self.food_eaten += accepted;
        self.hunger = (self.hunger - self.config.hunger_relief_per_food_unit * accepted).max(0.0);
        accepted
    }
}

/// A single placeholder food source.
///
/// Phase 6 replaces this with distributed, regrowing food. For phase 4 it is a
/// small patch that the fly can contact and eat from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoodPatch {
    /// World position `[x, y]`.
    pub position: [f64; 2],
    /// Food remaining, in food units.
    pub amount: f32,
    /// Contact radius, in world units.
    pub radius: f64,
    /// Maximum ingestion rate, in food units per second.
    pub bite_rate: f32,
}

impl FoodPatch {
    /// Create a food patch.
    pub fn new(position: [f64; 2], amount: f32, radius: f64, bite_rate: f32) -> Self {
        Self {
            position,
            amount,
            radius,
            bite_rate,
        }
    }

    /// Check that the patch is usable.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.position[0].is_finite() || !self.position[1].is_finite() {
            return Err("food position must be finite");
        }
        for (name, value) in [
            ("food amount", self.amount),
            ("food radius", self.radius as f32),
            ("food bite_rate", self.bite_rate),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(match name {
                    "food amount" => "food amount must be finite and non-negative",
                    "food radius" => "food radius must be finite and non-negative",
                    _ => "food bite_rate must be finite and non-negative",
                });
            }
        }
        Ok(())
    }

    /// Whether the patch still has food and can be eaten from.
    pub fn is_available(&self) -> bool {
        self.amount > 0.0 && self.radius > 0.0 && self.bite_rate > 0.0
    }
}

fn clamp_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunger_rises_and_energy_drains_with_activity() {
        let mut state = SurvivalState::new(SurvivalConfig::default());
        let hunger = state.hunger;
        let energy = state.energy;
        for _ in 0..1_000 {
            state.update(0.01, 1.0);
        }
        assert!(state.hunger > hunger);
        assert!(state.energy < energy);
        assert!((0.0..=1.0).contains(&state.energy));
    }

    #[test]
    fn rest_is_entered_and_left_with_hysteresis() {
        let mut state = SurvivalState::new(SurvivalConfig::default());
        state.energy = state.config.rest_enter_energy - 0.01;
        state.update(0.01, 0.0);
        assert!(state.resting);
        assert!(state.energy > 0.0);

        let mut exited = false;
        for _ in 0..2_000 {
            state.update(0.01, 0.0);
            if !state.resting {
                exited = true;
                break;
            }
        }
        assert!(exited, "energy should have recovered above exit");
        assert!(state.energy >= state.config.rest_exit_energy);
        assert!(state.rest_time_s > 0.0);
    }

    #[test]
    fn metabolism_turns_gut_contents_into_energy() {
        let mut state = SurvivalState::new(SurvivalConfig::default());
        state.energy = 0.5;
        let before = state.hunger;
        let accepted = state.feed(1.0);
        assert!((accepted - 1.0).abs() < 1e-6);
        assert!(state.gut > 0.0);
        assert!(state.hunger < before);
        assert!(state.food_eaten > 0.0);

        let gut_before = state.gut;
        let energy_before = state.energy;
        for _ in 0..100 {
            state.update(0.01, 0.0);
        }
        assert!(state.gut < gut_before);
        assert!(state.energy > energy_before, "digestion should add energy");
    }

    #[test]
    fn feeding_is_capped_by_gut_capacity() {
        let mut state = SurvivalState::new(SurvivalConfig::default());
        let accepted = state.feed(state.config.max_gut * 2.0);
        assert!((accepted - state.config.max_gut).abs() < 1e-6);
        assert!((state.gut - state.config.max_gut).abs() < 1e-6);
        assert_eq!(state.feed(1.0), 0.0);
    }

    #[test]
    fn hunger_raises_odour_gain_and_low_energy_dims_vision() {
        let mut state = SurvivalState::new(SurvivalConfig::default());
        let sated = state.modulation();
        state.hunger = 1.0;
        let hungry = state.modulation();
        assert!(hungry.odour_gain > sated.odour_gain);
        assert!(hungry.background_gain > sated.background_gain);

        state.hunger = 0.0;
        state.energy = 1.0;
        let rested = state.modulation();
        state.energy = 0.0;
        let tired = state.modulation();
        assert!(tired.vision_gain < rested.vision_gain);
        assert!(tired.background_gain < rested.background_gain);
    }

    #[test]
    fn resting_reduces_background_drive() {
        let mut state = SurvivalState::new(SurvivalConfig::default());
        state.energy = 0.8;
        let awake = state.modulation().background_gain;
        state.resting = true;
        let resting = state.modulation().background_gain;
        assert!(resting < awake);
    }

    #[test]
    fn modulation_applies_gains_and_clamps() {
        let modulation = SurvivalModulation {
            vision_gain: 2.0,
            odour_gain: 0.5,
            touch_gain: 1.0,
            background_gain: 1.0,
        };
        let frame = SensorFrame {
            vision_left: 0.8,
            vision_right: 0.4,
            odour: 1.0,
            touch: 0.25,
        };
        let out = modulation.apply(frame);
        assert_eq!(out.vision_left, 1.0);
        assert!((out.vision_right - 0.8).abs() < 1e-6);
        assert!((out.odour - 0.5).abs() < 1e-6);
        assert!((out.touch - 0.25).abs() < 1e-6);
    }

    #[test]
    fn invalid_survival_config_is_rejected() {
        let mut config = SurvivalConfig::default();
        assert!(config.validate().is_ok());
        config.rest_enter_energy = 0.7;
        config.rest_exit_energy = 0.6;
        assert!(config.validate().is_err());
        config = SurvivalConfig::default();
        config.low_energy_vision_gain = 1.5;
        assert!(config.validate().is_err());
        config = SurvivalConfig::default();
        config.rest_enter_energy = f32::NAN;
        assert!(config.validate().is_err());
    }

    #[test]
    fn food_patch_validation_and_availability() {
        let patch = FoodPatch::new([0.0, 0.0], 1.0, 10.0, 0.5);
        assert!(patch.validate().is_ok());
        assert!(patch.is_available());
        let empty = FoodPatch::new([0.0, 0.0], 0.0, 10.0, 0.5);
        assert!(!empty.is_available());
        assert!(FoodPatch::new([f64::NAN, 0.0], 1.0, 1.0, 1.0)
            .validate()
            .is_err());
    }
}

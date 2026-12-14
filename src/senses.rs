//! Receptor encoding for the organism.
//!
//! The fly has four receptor pools: left and right vision, odour, and touch.
//! A [`SensorFrame`] holds normalised sensory intensity, and
//! [`receptor_currents`] turns that frame into one-step currents.
//!
//! This module is only the encoder. The phase-6 [`crate::world::World`] samples
//! light, food odour, and touch proximity from the environment and produces the
//! frame. This is receptor encoding, not perception: there is no image, no odour
//! diffusion model, and no object recognition.

/// Normalised receptor intensity. Every field is in `[0, 1]` after clamping.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SensorFrame {
    /// Left-eye light intensity.
    pub vision_left: f32,
    /// Right-eye light intensity.
    pub vision_right: f32,
    /// Odour concentration.
    pub odour: f32,
    /// Touch/contact intensity.
    pub touch: f32,
}

impl SensorFrame {
    /// Clamp every channel to `[0, 1]`, mapping non-finite values to zero.
    pub fn clamped(self) -> Self {
        Self {
            vision_left: clamp_unit(self.vision_left),
            vision_right: clamp_unit(self.vision_right),
            odour: clamp_unit(self.odour),
            touch: clamp_unit(self.touch),
        }
    }

    /// Left-minus-right visual intensity. Positive means the left eye is
    /// brighter.
    pub fn vision_asymmetry(self) -> f32 {
        self.vision_left - self.vision_right
    }

    /// Mean visual intensity.
    pub fn vision_mean(self) -> f32 {
        0.5 * (self.vision_left + self.vision_right)
    }
}

/// Receptor-current parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SenseConfig {
    /// Baseline current applied to every receptor neuron, in mV.
    pub tonic_mv: f32,
    /// Additional current at full visual intensity, in mV.
    pub vision_gain_mv: f32,
    /// Additional current at full odour concentration, in mV.
    pub odour_gain_mv: f32,
    /// Additional current at full touch intensity, in mV.
    pub touch_gain_mv: f32,
}

impl Default for SenseConfig {
    fn default() -> Self {
        Self {
            tonic_mv: 3.0,
            vision_gain_mv: 30.0,
            odour_gain_mv: 30.0,
            touch_gain_mv: 30.0,
        }
    }
}

impl SenseConfig {
    /// Check that gains are finite and non-negative.
    pub fn validate(&self) -> Result<(), &'static str> {
        for (name, value) in [
            ("tonic_mv", self.tonic_mv),
            ("vision_gain_mv", self.vision_gain_mv),
            ("odour_gain_mv", self.odour_gain_mv),
            ("touch_gain_mv", self.touch_gain_mv),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(match name {
                    "tonic_mv" => "tonic_mv must be finite and non-negative",
                    "vision_gain_mv" => "vision_gain_mv must be finite and non-negative",
                    "odour_gain_mv" => "odour_gain_mv must be finite and non-negative",
                    _ => "touch_gain_mv must be finite and non-negative",
                });
            }
        }
        Ok(())
    }
}

/// Current delivered to each receptor pool for one simulation step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReceptorCurrents {
    /// Current for the left visual pool, in mV.
    pub vision_left_mv: f32,
    /// Current for the right visual pool, in mV.
    pub vision_right_mv: f32,
    /// Current for the odour pool, in mV.
    pub odour_mv: f32,
    /// Current for the touch pool, in mV.
    pub touch_mv: f32,
}

/// Map a sensor frame to receptor currents.
///
/// The frame is clamped first, so intensities outside `[0, 1]` cannot inject
/// absurd currents. Tonic current is present even in darkness or silence.
pub fn receptor_currents(frame: &SensorFrame, config: &SenseConfig) -> ReceptorCurrents {
    let frame = frame.clamped();
    ReceptorCurrents {
        vision_left_mv: config.tonic_mv + config.vision_gain_mv * frame.vision_left,
        vision_right_mv: config.tonic_mv + config.vision_gain_mv * frame.vision_right,
        odour_mv: config.tonic_mv + config.odour_gain_mv * frame.odour,
        touch_mv: config.tonic_mv + config.touch_gain_mv * frame.touch,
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
    fn frames_and_currents_are_clamped() {
        let frame = SensorFrame {
            vision_left: 2.0,
            vision_right: -1.0,
            odour: f32::NAN,
            touch: 0.5,
        }
        .clamped();
        assert_eq!(frame.vision_left, 1.0);
        assert_eq!(frame.vision_right, 0.0);
        assert_eq!(frame.odour, 0.0);
        assert_eq!(frame.touch, 0.5);

        let currents = receptor_currents(&frame, &SenseConfig::default());
        assert!((currents.vision_left_mv - 33.0).abs() < 1e-5);
        assert!((currents.vision_right_mv - 3.0).abs() < 1e-5);
        assert!((currents.odour_mv - 3.0).abs() < 1e-5);
    }

    #[test]
    fn tonic_current_is_present_without_stimulus() {
        let currents = receptor_currents(&SensorFrame::default(), &SenseConfig::default());
        assert_eq!(currents.vision_left_mv, 3.0);
        assert_eq!(currents.vision_right_mv, 3.0);
        assert_eq!(currents.odour_mv, 3.0);
        assert_eq!(currents.touch_mv, 3.0);
    }

    #[test]
    fn invalid_sense_config_is_rejected() {
        let mut config = SenseConfig::default();
        assert!(config.validate().is_ok());
        config.vision_gain_mv = -1.0;
        assert!(config.validate().is_err());
        config = SenseConfig::default();
        config.odour_gain_mv = f32::NAN;
        assert!(config.validate().is_err());
    }
}

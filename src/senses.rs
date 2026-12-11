//! Receptor encoding for the phase-3 organism.
//!
//! The fly has four receptor pools: left and right vision, odour, and touch.
//! A [`SensorFrame`] holds normalised sensory intensity, [`receptor_currents`]
//! turns that frame into currents, and [`sample_scene`] derives a frame from a
//! tiny placeholder scene so the demo can run closed-loop.
//!
//! This is receptor encoding, not perception. There is no image, no odour
//! diffusion model, and no object recognition. The phase-6 environment will
//! replace the placeholder scene with a real world.

use crate::body::wrap_angle;

/// Angular offset of each eye from the heading, in radians.
const EYE_OFFSET: f32 = 0.45;
/// Width of each eye's angular response, in radians.
const EYE_SPREAD: f32 = 0.55;
/// Distance at which light attenuation halves, in world units.
const LIGHT_SCALE: f64 = 400.0;
/// Distance at which odour concentration falls by `1/e`, in world units.
const ODOUR_SCALE: f64 = 250.0;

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

/// A deliberately small sensory scene used by the phase-3 demo.
///
/// It is not the phase-6 world: there is no food, no obstacle collision, and
/// no diffusion. It only gives the receptors something to measure while the
/// body moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SensoryScene {
    /// Light-source position `[x, y]`.
    pub light: [f64; 2],
    /// Light intensity at the source, normally in `[0, 1]`.
    pub light_intensity: f32,
    /// Odour-source position `[x, y]`.
    pub odour: [f64; 2],
    /// Odour intensity at the source, normally in `[0, 1]`.
    pub odour_intensity: f32,
    /// x coordinate of a vertical touch surface.
    pub touch_x: f64,
    /// Distance over which the touch surface is felt.
    pub touch_range: f64,
}

impl Default for SensoryScene {
    fn default() -> Self {
        Self {
            light: [250.0, 180.0],
            light_intensity: 1.0,
            odour: [-200.0, 220.0],
            odour_intensity: 0.9,
            touch_x: 400.0,
            touch_range: 80.0,
        }
    }
}

/// Sample the scene from a body pose.
pub fn sample_scene(scene: &SensoryScene, position: [f64; 2], heading: f32) -> SensorFrame {
    let [x, y] = position;

    let light_dx = scene.light[0] - x;
    let light_dy = scene.light[1] - y;
    let light_distance = light_dx.hypot(light_dy);
    let light_angle = light_dy.atan2(light_dx) as f32;
    let relative_light = wrap_angle(light_angle - heading);
    let light_attenuation = 1.0 / (1.0 + light_distance / LIGHT_SCALE);
    let light_intensity = clamp_unit(scene.light_intensity * light_attenuation as f32);
    let vision_left = light_intensity * eye_response(relative_light, EYE_OFFSET);
    let vision_right = light_intensity * eye_response(relative_light, -EYE_OFFSET);

    let odour_dx = scene.odour[0] - x;
    let odour_dy = scene.odour[1] - y;
    let odour_distance = odour_dx.hypot(odour_dy);
    let odour = clamp_unit(scene.odour_intensity * (-(odour_distance / ODOUR_SCALE) as f32).exp());

    let gap = (scene.touch_x - x).max(0.0);
    let touch = if scene.touch_range <= 0.0 {
        0.0
    } else {
        clamp_unit((1.0 - gap / scene.touch_range) as f32)
    };

    SensorFrame {
        vision_left,
        vision_right,
        odour,
        touch,
    }
    .clamped()
}

fn eye_response(relative_angle: f32, eye_offset: f32) -> f32 {
    let delta = wrap_angle(relative_angle - eye_offset);
    (-(delta * delta) / (2.0 * EYE_SPREAD * EYE_SPREAD)).exp()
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
    fn a_light_on_the_left_excites_the_left_eye_more() {
        let scene = SensoryScene {
            light: [200.0, 80.0],
            ..SensoryScene::default()
        };
        let frame = sample_scene(&scene, [0.0, 0.0], 0.0);
        assert!(frame.vision_left > frame.vision_right);
        assert!(frame.vision_asymmetry() > 0.0);

        let scene = SensoryScene {
            light: [200.0, -80.0],
            ..SensoryScene::default()
        };
        let frame = sample_scene(&scene, [0.0, 0.0], 0.0);
        assert!(frame.vision_right > frame.vision_left);
        assert!(frame.vision_asymmetry() < 0.0);
    }

    #[test]
    fn vision_and_odour_attenuate_with_distance() {
        let scene = SensoryScene::default();
        let near = sample_scene(&scene, [200.0, 150.0], 0.0);
        let far = sample_scene(&scene, [-1000.0, -1000.0], 0.0);
        assert!(near.vision_mean() > far.vision_mean());
        assert!(near.odour > far.odour);
    }

    #[test]
    fn touch_rises_near_the_surface() {
        let scene = SensoryScene::default();
        let far = sample_scene(&scene, [0.0, 0.0], 0.0);
        let near = sample_scene(&scene, [scene.touch_x - 10.0, 0.0], 0.0);
        let past = sample_scene(&scene, [scene.touch_x + 10.0, 0.0], 0.0);
        assert_eq!(far.touch, 0.0);
        assert!(near.touch > 0.0);
        assert_eq!(past.touch, 1.0);
    }

    #[test]
    fn scene_frames_stay_in_the_unit_interval() {
        let scene = SensoryScene {
            light_intensity: 100.0,
            odour_intensity: 100.0,
            ..SensoryScene::default()
        };
        let frame = sample_scene(&scene, [0.0, 0.0], 0.0);
        for value in [
            frame.vision_left,
            frame.vision_right,
            frame.odour,
            frame.touch,
        ] {
            assert!((0.0..=1.0).contains(&value));
        }
    }
}

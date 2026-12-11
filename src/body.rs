//! The fly's body and its physical response to motor commands.
//!
//! Phase 3 deliberately keeps the body simple: a point mass on an open 2D
//! plane with position, heading, forward speed, and turn rate. It has no
//! sprite, collision geometry, altitude, or metabolism yet.
//!
//! The important rule is that the body never reads sensory state, behaviour
//! names, or a script. It receives only a [`MotorDrive`] decoded from motor
//! neuron spikes and integrates it with explicit physics.

/// Tunable body physics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyConfig {
    /// Forward acceleration produced by one hertz of above-threshold motor
    /// activity, in world units per second squared.
    pub thrust_gain: f32,
    /// Linear drag coefficient in inverse seconds.
    pub linear_drag: f32,
    /// Angular acceleration produced by one hertz of motor imbalance, in
    /// radians per second squared.
    pub turn_gain: f32,
    /// Angular drag coefficient in inverse seconds.
    pub turn_drag: f32,
    /// Maximum forward speed in world units per second.
    pub max_speed: f32,
    /// Maximum absolute turn rate in radians per second.
    pub max_turn_rate: f32,
}

impl Default for BodyConfig {
    fn default() -> Self {
        Self {
            thrust_gain: 1.0,
            linear_drag: 0.6,
            turn_gain: 2.0,
            turn_drag: 4.0,
            max_speed: 40.0,
            max_turn_rate: 3.0,
        }
    }
}

impl BodyConfig {
    /// Check that the physics constants are usable.
    pub fn validate(&self) -> Result<(), &'static str> {
        for (name, value) in [
            ("thrust_gain", self.thrust_gain),
            ("linear_drag", self.linear_drag),
            ("turn_gain", self.turn_gain),
            ("turn_drag", self.turn_drag),
            ("max_speed", self.max_speed),
            ("max_turn_rate", self.max_turn_rate),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(match name {
                    "thrust_gain" => "thrust_gain must be finite and non-negative",
                    "linear_drag" => "linear_drag must be finite and non-negative",
                    "turn_gain" => "turn_gain must be finite and non-negative",
                    "turn_drag" => "turn_drag must be finite and non-negative",
                    "max_speed" => "max_speed must be finite and non-negative",
                    _ => "max_turn_rate must be finite and non-negative",
                });
            }
        }
        if self.max_turn_rate == 0.0 && self.turn_gain > 0.0 {
            return Err("max_turn_rate must be positive when turn_gain is non-zero");
        }
        Ok(())
    }
}

/// Mean filtered firing rates of the three motor channels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotorRates {
    /// Mean forward-motor rate in Hz.
    pub forward_hz: f32,
    /// Mean left-turn motor rate in Hz.
    pub left_hz: f32,
    /// Mean right-turn motor rate in Hz.
    pub right_hz: f32,
}

/// Command sent from the motor readout to the body.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotorDrive {
    /// Above-threshold forward drive in Hz.
    pub forward_hz: f32,
    /// Left-minus-right drive in Hz. Positive turns counter-clockwise (left).
    pub turn_hz: f32,
}

/// Position and physical state of the fly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    /// World x coordinate.
    pub x: f64,
    /// World y coordinate.
    pub y: f64,
    /// Heading in radians. Zero points along positive x.
    pub heading: f32,
    /// Forward speed in world units per second.
    pub speed: f32,
    /// Angular velocity in radians per second.
    pub turn_rate: f32,
    /// Total path length travelled, in world units.
    pub distance_travelled: f64,
    /// Physics parameters.
    pub config: BodyConfig,
}

impl Body {
    /// Create a body at the origin, facing positive x, at rest.
    pub fn new(config: BodyConfig) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            heading: 0.0,
            speed: 0.0,
            turn_rate: 0.0,
            distance_travelled: 0.0,
            config,
        }
    }

    /// Create a body at a specific pose.
    pub fn at(config: BodyConfig, x: f64, y: f64, heading: f32) -> Self {
        Self {
            x,
            y,
            heading: wrap_angle(heading),
            ..Self::new(config)
        }
    }

    /// Position as `[x, y]`.
    pub fn position(&self) -> [f64; 2] {
        [self.x, self.y]
    }

    /// Integrate one timestep from a motor drive.
    ///
    /// The body accelerates forward along its heading, experiences linear
    /// drag, accelerates its turn rate from the left/right imbalance, and then
    /// integrates heading and position. No sensory or behavioural state is
    /// consulted here.
    pub fn step(&mut self, drive: MotorDrive, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }

        let thrust = drive.forward_hz.max(0.0) * self.config.thrust_gain;
        self.speed += (thrust - self.config.linear_drag * self.speed) * dt_s;
        self.speed = self.speed.clamp(0.0, self.config.max_speed);

        let turn_acceleration = drive.turn_hz * self.config.turn_gain;
        self.turn_rate += (turn_acceleration - self.config.turn_drag * self.turn_rate) * dt_s;
        self.turn_rate = self
            .turn_rate
            .clamp(-self.config.max_turn_rate, self.config.max_turn_rate);

        self.heading = wrap_angle(self.heading + self.turn_rate * dt_s);

        let dx = f64::from(self.speed) * f64::from(self.heading.cos()) * f64::from(dt_s);
        let dy = f64::from(self.speed) * f64::from(self.heading.sin()) * f64::from(dt_s);
        self.x += dx;
        self.y += dy;
        self.distance_travelled += (dx * dx + dy * dy).sqrt();
    }
}

/// Wrap an angle to `[-pi, pi)`.
pub fn wrap_angle(angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    let tau = std::f32::consts::TAU;
    let wrapped = (angle + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI;
    if wrapped >= std::f32::consts::PI {
        wrapped - tau
    } else {
        wrapped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step_for(body: &mut Body, drive: MotorDrive, seconds: f32) {
        let dt = 0.001;
        let steps = (seconds / dt) as usize;
        for _ in 0..steps {
            body.step(drive, dt);
        }
    }

    #[test]
    fn a_body_at_rest_stays_put() {
        let mut body = Body::new(BodyConfig::default());
        step_for(&mut body, MotorDrive::default(), 1.0);
        assert_eq!(body.position(), [0.0, 0.0]);
        assert_eq!(body.speed, 0.0);
        assert_eq!(body.distance_travelled, 0.0);
    }

    #[test]
    fn forward_drive_moves_along_heading() {
        let mut body = Body::new(BodyConfig::default());
        step_for(
            &mut body,
            MotorDrive {
                forward_hz: 10.0,
                turn_hz: 0.0,
            },
            1.0,
        );
        assert!(body.x > 1.0, "x = {}", body.x);
        assert!(body.y.abs() < 1e-4);
        assert!(body.speed > 0.0);
        assert!((body.distance_travelled - body.x.abs()).abs() < 1e-4);
    }

    #[test]
    fn turning_changes_heading_and_curves_the_path() {
        let mut body = Body::new(BodyConfig::default());
        step_for(
            &mut body,
            MotorDrive {
                forward_hz: 10.0,
                turn_hz: 5.0,
            },
            1.0,
        );
        assert!(body.heading > 0.0);
        assert!(body.turn_rate > 0.0);
        assert!(body.y > 0.0, "y = {}", body.y);
    }

    #[test]
    fn body_slows_down_without_thrust() {
        let mut body = Body::new(BodyConfig::default());
        body.speed = 20.0;
        step_for(&mut body, MotorDrive::default(), 1.0);
        assert!(body.speed < 20.0);
    }

    #[test]
    fn speed_and_turn_rate_are_limited() {
        let config = BodyConfig {
            max_speed: 5.0,
            max_turn_rate: 1.0,
            ..BodyConfig::default()
        };
        let mut body = Body::new(config);
        step_for(
            &mut body,
            MotorDrive {
                forward_hz: 1000.0,
                turn_hz: 1000.0,
            },
            5.0,
        );
        assert!(body.speed <= 5.0);
        assert!(body.turn_rate <= 1.0);
    }

    #[test]
    fn wrap_angle_keeps_angles_bounded() {
        for angle in [-10.0, -std::f32::consts::PI, 0.0, 6.5, 10.0] {
            let wrapped = wrap_angle(angle);
            assert!(
                (-std::f32::consts::PI..std::f32::consts::PI).contains(&wrapped)
                    || wrapped == -std::f32::consts::PI
            );
        }
        assert!((wrap_angle(std::f32::consts::TAU) - 0.0).abs() < 1e-6);
    }
}

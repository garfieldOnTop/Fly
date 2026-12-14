//! Phase 6 environment: a navigable 2D world with food, obstacles, light,
//! odour, touch surfaces, and rectangular bounds.
//!
//! The world is the organism's only source of external sensory input. It owns
//! mutable state (food remaining and elapsed time) and it turns a body pose into
//! a [`SensorFrame`]. It never writes motor commands: the network still decides
//! what to spike, and the body still moves only from decoded motor activity.
//!
//! This is a reduced world, not a physical simulation:
//!
//! * light is a point source with distance attenuation and obstacle occlusion;
//! * odour is a scalar concentration from food sources, attenuated by distance
//!   and walls;
//! * touch is proximity to boundaries, solid obstacles, and non-solid surfaces;
//! * obstacles are circles or axis-aligned rectangles, and collision pushes the
//!   body out and damps its speed;
//! * food sources deplete on contact and regrow toward a capacity.
//!
//! There is no fluid dynamics, odour plume, texture, image, or articulated
//! geometry. Persistence to disk is phase 7; in-memory snapshots are provided so
//! the world travels with the organism today.

use crate::body::wrap_angle;
use crate::senses::SensorFrame;

/// Angular offset of each eye from the heading, in radians.
const EYE_OFFSET: f32 = 0.45;
/// Width of each eye's angular response, in radians.
const EYE_SPREAD: f32 = 0.55;
/// Fraction of odour that leaks through an obstacle. A wall is not perfectly
/// odour-tight in this reduced model.
const ODOUR_THROUGH_WALL: f64 = 0.10;

/// Axis-aligned world bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// Minimum x coordinate.
    pub min_x: f64,
    /// Maximum x coordinate.
    pub max_x: f64,
    /// Minimum y coordinate.
    pub min_y: f64,
    /// Maximum y coordinate.
    pub max_y: f64,
}

impl Bounds {
    /// Create rectangular bounds.
    pub fn new(min_x: f64, max_x: f64, min_y: f64, max_y: f64) -> Self {
        Self {
            min_x,
            max_x,
            min_y,
            max_y,
        }
    }

    /// Bounds with the given half extents centred on the origin.
    pub fn centred(half_width: f64, half_height: f64) -> Self {
        Self::new(-half_width, half_width, -half_height, half_height)
    }

    /// Width in world units.
    pub fn width(&self) -> f64 {
        (self.max_x - self.min_x).max(0.0)
    }

    /// Height in world units.
    pub fn height(&self) -> f64 {
        (self.max_y - self.min_y).max(0.0)
    }

    /// Centre of the rectangle.
    pub fn centre(&self) -> [f64; 2] {
        [
            0.5 * (self.min_x + self.max_x),
            0.5 * (self.min_y + self.max_y),
        ]
    }

    /// Check that the bounds are finite and non-empty.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.min_x.is_finite()
            || !self.max_x.is_finite()
            || !self.min_y.is_finite()
            || !self.max_y.is_finite()
        {
            return Err("world bounds must be finite");
        }
        if self.min_x >= self.max_x || self.min_y >= self.max_y {
            return Err("world bounds must have a positive width and height");
        }
        Ok(())
    }

    /// Clamp a point inside the bounds, keeping `margin` from every wall.
    pub fn clamp(&self, point: [f64; 2], margin: f64) -> [f64; 2] {
        let margin = margin.max(0.0);
        let min_x = self.min_x + margin;
        let max_x = self.max_x - margin;
        let min_y = self.min_y + margin;
        let max_y = self.max_y - margin;
        let x = if min_x <= max_x {
            point[0].clamp(min_x, max_x)
        } else {
            0.5 * (self.min_x + self.max_x)
        };
        let y = if min_y <= max_y {
            point[1].clamp(min_y, max_y)
        } else {
            0.5 * (self.min_y + self.max_y)
        };
        [x, y]
    }

    /// Distance from a point to the nearest wall, or zero if outside.
    pub fn distance_to_edge(&self, point: [f64; 2]) -> f64 {
        let dx = (point[0] - self.min_x).min(self.max_x - point[0]).max(0.0);
        let dy = (point[1] - self.min_y).min(self.max_y - point[1]).max(0.0);
        dx.min(dy)
    }
}

/// A point light source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightSource {
    /// World position `[x, y]`.
    pub position: [f64; 2],
    /// Intensity at the source, normally in `[0, 1]`.
    pub intensity: f32,
}

impl LightSource {
    /// Create a light source.
    pub fn new(position: [f64; 2], intensity: f32) -> Self {
        Self {
            position,
            intensity,
        }
    }

    /// Validate the position and intensity.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.position[0].is_finite() || !self.position[1].is_finite() {
            return Err("light position must be finite");
        }
        if !self.intensity.is_finite() || self.intensity < 0.0 {
            return Err("light intensity must be finite and non-negative");
        }
        Ok(())
    }
}

/// A depleting, regrowing food source. Food is also the world's odour source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoodSource {
    /// World position `[x, y]`.
    pub position: [f64; 2],
    /// Food remaining, in food units.
    pub amount: f32,
    /// Capacity the source regrows toward, in food units.
    pub max_amount: f32,
    /// Contact radius, in world units.
    pub radius: f64,
    /// Maximum ingestion rate, in food units per second.
    pub bite_rate: f32,
    /// Regrowth rate toward capacity, in food units per second.
    pub regrowth_per_s: f32,
    /// Odour intensity at the source when full.
    pub odour_intensity: f32,
}

impl FoodSource {
    /// Create a food source.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        position: [f64; 2],
        amount: f32,
        max_amount: f32,
        radius: f64,
        bite_rate: f32,
        regrowth_per_s: f32,
        odour_intensity: f32,
    ) -> Self {
        Self {
            position,
            amount,
            max_amount,
            radius,
            bite_rate,
            regrowth_per_s,
            odour_intensity,
        }
    }

    /// Check that the source is usable.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.position[0].is_finite() || !self.position[1].is_finite() {
            return Err("food position must be finite");
        }
        for (name, value) in [
            ("food amount", self.amount),
            ("food capacity", self.max_amount),
            ("food radius", self.radius as f32),
            ("food bite_rate", self.bite_rate),
            ("food regrowth_per_s", self.regrowth_per_s),
            ("food odour_intensity", self.odour_intensity),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(match name {
                    "food amount" => "food amount must be finite and non-negative",
                    "food capacity" => "food capacity must be finite and non-negative",
                    "food radius" => "food radius must be finite and non-negative",
                    "food bite_rate" => "food bite_rate must be finite and non-negative",
                    "food regrowth_per_s" => "food regrowth_per_s must be finite and non-negative",
                    _ => "food odour_intensity must be finite and non-negative",
                });
            }
        }
        if self.amount > self.max_amount + 1e-6 {
            return Err("food amount cannot exceed capacity");
        }
        Ok(())
    }

    /// Whether the source still has food and can be eaten from.
    pub fn is_available(&self) -> bool {
        self.amount > 0.0 && self.radius > 0.0 && self.bite_rate > 0.0
    }

    /// Remaining fraction of capacity, in `[0, 1]`.
    pub fn fraction(&self) -> f32 {
        if self.max_amount > 0.0 {
            (self.amount / self.max_amount).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// A solid obstacle. Obstacles block movement, light, and most odour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Obstacle {
    /// Circular obstacle.
    Circle {
        /// Centre `[x, y]`.
        centre: [f64; 2],
        /// Radius in world units.
        radius: f64,
    },
    /// Axis-aligned rectangular obstacle.
    Rect {
        /// Centre `[x, y]`.
        centre: [f64; 2],
        /// Half extents `[x, y]`.
        half_extents: [f64; 2],
    },
}

impl Obstacle {
    /// Create a circular obstacle.
    pub fn circle(centre: [f64; 2], radius: f64) -> Self {
        Self::Circle { centre, radius }
    }

    /// Create a rectangular obstacle.
    pub fn rect(centre: [f64; 2], half_extents: [f64; 2]) -> Self {
        Self::Rect {
            centre,
            half_extents,
        }
    }

    /// Check that the obstacle has a finite position and non-negative size.
    pub fn validate(&self) -> Result<(), &'static str> {
        match *self {
            Obstacle::Circle { centre, radius } => {
                if !centre[0].is_finite() || !centre[1].is_finite() {
                    return Err("obstacle centre must be finite");
                }
                if !radius.is_finite() || radius < 0.0 {
                    return Err("obstacle radius must be finite and non-negative");
                }
            }
            Obstacle::Rect {
                centre,
                half_extents,
            } => {
                if !centre[0].is_finite() || !centre[1].is_finite() {
                    return Err("obstacle centre must be finite");
                }
                if !half_extents[0].is_finite()
                    || !half_extents[1].is_finite()
                    || half_extents[0] < 0.0
                    || half_extents[1] < 0.0
                {
                    return Err("obstacle half extents must be finite and non-negative");
                }
            }
        }
        Ok(())
    }

    /// Whether a point lies inside the obstacle.
    pub fn contains(&self, point: [f64; 2]) -> bool {
        match *self {
            Obstacle::Circle { centre, radius } => {
                let dx = point[0] - centre[0];
                let dy = point[1] - centre[1];
                dx * dx + dy * dy <= radius * radius
            }
            Obstacle::Rect {
                centre,
                half_extents,
            } => {
                (point[0] - centre[0]).abs() <= half_extents[0]
                    && (point[1] - centre[1]).abs() <= half_extents[1]
            }
        }
    }

    /// Distance from a point to the obstacle surface, or zero inside.
    pub fn distance_to(&self, point: [f64; 2]) -> f64 {
        match *self {
            Obstacle::Circle { centre, radius } => {
                let dx = point[0] - centre[0];
                let dy = point[1] - centre[1];
                (dx.hypot(dy) - radius).max(0.0)
            }
            Obstacle::Rect {
                centre,
                half_extents,
            } => {
                let x = point[0].clamp(centre[0] - half_extents[0], centre[0] + half_extents[0]);
                let y = point[1].clamp(centre[1] - half_extents[1], centre[1] + half_extents[1]);
                (point[0] - x).hypot(point[1] - y)
            }
        }
    }

    /// Push a point with `margin` radius out of the obstacle.
    ///
    /// Returns `None` when the point is already clear.
    pub fn push_out(&self, point: [f64; 2], margin: f64) -> Option<[f64; 2]> {
        let margin = margin.max(0.0);
        match *self {
            Obstacle::Circle { centre, radius } => {
                let min_distance = radius + margin;
                let dx = point[0] - centre[0];
                let dy = point[1] - centre[1];
                let distance = dx.hypot(dy);
                if distance >= min_distance {
                    return None;
                }
                if distance <= 1e-12 {
                    Some([centre[0] + min_distance, centre[1]])
                } else {
                    Some([
                        centre[0] + dx / distance * min_distance,
                        centre[1] + dy / distance * min_distance,
                    ])
                }
            }
            Obstacle::Rect {
                centre,
                half_extents,
            } => {
                let left = centre[0] - half_extents[0] - margin;
                let right = centre[0] + half_extents[0] + margin;
                let bottom = centre[1] - half_extents[1] - margin;
                let top = centre[1] + half_extents[1] + margin;
                if point[0] <= left || point[0] >= right || point[1] <= bottom || point[1] >= top {
                    return None;
                }
                let to_left = point[0] - left;
                let to_right = right - point[0];
                let to_bottom = point[1] - bottom;
                let to_top = top - point[1];
                let nearest = to_left.min(to_right).min(to_bottom).min(to_top);
                let mut pushed = point;
                if nearest == to_left {
                    pushed[0] = left;
                } else if nearest == to_right {
                    pushed[0] = right;
                } else if nearest == to_bottom {
                    pushed[1] = bottom;
                } else {
                    pushed[1] = top;
                }
                Some(pushed)
            }
        }
    }

    /// Whether a segment touches or crosses the obstacle.
    pub fn blocks_segment(&self, a: [f64; 2], b: [f64; 2]) -> bool {
        match *self {
            Obstacle::Circle { centre, radius } => {
                distance_point_segment_squared(centre, a, b) <= radius * radius
            }
            Obstacle::Rect {
                centre,
                half_extents,
            } => segment_intersects_rect(a, b, centre, half_extents),
        }
    }
}

/// A non-solid tactile surface, such as a ridge or a wall the fly can feel but
/// pass over in this reduced model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    /// First endpoint `[x, y]`.
    pub a: [f64; 2],
    /// Second endpoint `[x, y]`.
    pub b: [f64; 2],
    /// Distance over which the surface can be felt.
    pub touch_range: f64,
}

impl Surface {
    /// Create a surface segment.
    pub fn new(a: [f64; 2], b: [f64; 2], touch_range: f64) -> Self {
        Self { a, b, touch_range }
    }

    /// Check that the endpoints and range are usable.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.a[0].is_finite()
            || !self.a[1].is_finite()
            || !self.b[0].is_finite()
            || !self.b[1].is_finite()
        {
            return Err("surface endpoints must be finite");
        }
        if !self.touch_range.is_finite() || self.touch_range < 0.0 {
            return Err("surface touch_range must be finite and non-negative");
        }
        Ok(())
    }

    /// Distance from a point to the segment.
    pub fn distance_to(&self, point: [f64; 2]) -> f64 {
        distance_point_segment_squared(point, self.a, self.b).sqrt()
    }
}

/// Static world description, stored in [`crate::OrganismConfig`].
///
/// The food entries are initial states: [`World::new`] clones them into live
/// sources that deplete and regrow. The rest of the configuration is immutable
/// for the life of a world.
#[derive(Clone, Debug, PartialEq)]
pub struct WorldConfig {
    /// Rectangular world bounds.
    pub bounds: Bounds,
    /// Point light sources.
    pub lights: Vec<LightSource>,
    /// Initial food sources; food is also the odour source.
    pub food: Vec<FoodSource>,
    /// Solid obstacles.
    pub obstacles: Vec<Obstacle>,
    /// Non-solid tactile surfaces.
    pub surfaces: Vec<Surface>,
    /// Distance at which light attenuation halves, in world units.
    pub light_scale: f64,
    /// Distance at which odour concentration falls by `1/e`, in world units.
    pub odour_scale: f64,
    /// Default proximity range for touch from boundaries and obstacles.
    pub touch_range: f64,
    /// Body radius used for collision and wall margins, in world units.
    pub body_radius: f64,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            bounds: Bounds::new(-600.0, 600.0, -450.0, 450.0),
            lights: vec![
                LightSource::new([250.0, 180.0], 1.0),
                LightSource::new([-350.0, -250.0], 0.55),
            ],
            food: vec![
                FoodSource::new([-200.0, 220.0], 4.0, 8.0, 24.0, 0.5, 0.02, 0.9),
                FoodSource::new([330.0, -120.0], 4.0, 6.0, 22.0, 0.45, 0.015, 0.8),
                FoodSource::new([-400.0, -300.0], 4.0, 6.0, 22.0, 0.45, 0.015, 0.8),
            ],
            obstacles: vec![
                Obstacle::rect([0.0, -260.0], [220.0, 18.0]),
                Obstacle::circle([140.0, 40.0], 35.0),
            ],
            surfaces: vec![Surface::new([450.0, -200.0], [450.0, 200.0], 30.0)],
            light_scale: 400.0,
            odour_scale: 250.0,
            touch_range: 40.0,
            body_radius: 8.0,
        }
    }
}

impl WorldConfig {
    /// An empty, very large world with no stimuli. Useful for isolated neural
    /// experiments such as the conditioning demo.
    pub fn empty() -> Self {
        Self {
            bounds: Bounds::centred(1.0e6, 1.0e6),
            lights: Vec::new(),
            food: Vec::new(),
            obstacles: Vec::new(),
            surfaces: Vec::new(),
            light_scale: 400.0,
            odour_scale: 250.0,
            touch_range: 0.0,
            body_radius: 0.0,
        }
    }

    /// Validate every entity and scale in the world.
    pub fn validate(&self) -> Result<(), &'static str> {
        self.bounds.validate()?;
        if !self.light_scale.is_finite() || self.light_scale <= 0.0 {
            return Err("world light_scale must be finite and positive");
        }
        if !self.odour_scale.is_finite() || self.odour_scale <= 0.0 {
            return Err("world odour_scale must be finite and positive");
        }
        if !self.touch_range.is_finite() || self.touch_range < 0.0 {
            return Err("world touch_range must be finite and non-negative");
        }
        if !self.body_radius.is_finite() || self.body_radius < 0.0 {
            return Err("world body_radius must be finite and non-negative");
        }
        let half_min = 0.5 * self.bounds.width().min(self.bounds.height());
        if self.body_radius >= half_min && half_min > 0.0 {
            return Err("world body_radius must be smaller than the bounds");
        }
        for light in &self.lights {
            light.validate()?;
        }
        for food in &self.food {
            food.validate()?;
        }
        for obstacle in &self.obstacles {
            obstacle.validate()?;
        }
        for surface in &self.surfaces {
            surface.validate()?;
        }
        Ok(())
    }

    /// Total food originally configured, in food units.
    pub fn initial_food(&self) -> f32 {
        self.food.iter().map(|source| source.amount).sum()
    }

    /// Total food capacity of all sources, in food units.
    pub fn food_capacity(&self) -> f32 {
        self.food.iter().map(|source| source.max_amount).sum()
    }
}

/// Result of one feeding attempt.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Meal {
    /// Food accepted by the organism, in food units.
    pub accepted: f32,
    /// Index of the source that supplied the most food.
    pub source: Option<usize>,
    /// Position of the source that supplied the most food.
    pub position: Option<[f64; 2]>,
}

/// Mutable world state owned by the organism.
#[derive(Clone, Debug, PartialEq)]
pub struct World {
    config: WorldConfig,
    food: Vec<FoodSource>,
    time_s: f64,
}

impl World {
    /// Build a live world from a configuration.
    pub fn new(config: WorldConfig) -> Result<Self, &'static str> {
        config.validate()?;
        let food = config.food.clone();
        Ok(Self {
            config,
            food,
            time_s: 0.0,
        })
    }

    /// Static world configuration.
    pub fn config(&self) -> &WorldConfig {
        &self.config
    }

    /// Live food sources.
    pub fn food(&self) -> &[FoodSource] {
        &self.food
    }

    /// Live food sources, for inspection or experiment setup.
    pub fn food_mut(&mut self) -> &mut [FoodSource] {
        &mut self.food
    }

    /// Elapsed simulated time, in seconds.
    pub fn time_s(&self) -> f64 {
        self.time_s
    }

    /// Total food remaining, in food units.
    pub fn total_food(&self) -> f32 {
        self.food.iter().map(|source| source.amount).sum()
    }

    /// Advance regrowth and world time.
    pub fn step(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        for source in &mut self.food {
            if source.regrowth_per_s > 0.0 && source.amount < source.max_amount {
                source.amount =
                    (source.amount + source.regrowth_per_s * dt_s).min(source.max_amount);
            }
        }
        self.time_s += f64::from(dt_s);
    }

    /// Sample the world at a body pose.
    pub fn sample(&self, position: [f64; 2], heading: f32) -> SensorFrame {
        if !position[0].is_finite() || !position[1].is_finite() || !heading.is_finite() {
            return SensorFrame::default();
        }
        let (vision_left, vision_right) = self.sample_vision(position, heading);
        let odour = self.sample_odour(position);
        let touch = self.sample_touch(position);
        SensorFrame {
            vision_left,
            vision_right,
            odour,
            touch,
        }
        .clamped()
    }

    fn sample_vision(&self, position: [f64; 2], heading: f32) -> (f32, f32) {
        let mut left = 0.0f64;
        let mut right = 0.0f64;
        for light in &self.config.lights {
            if light.intensity <= 0.0 {
                continue;
            }
            let dx = light.position[0] - position[0];
            let dy = light.position[1] - position[1];
            let distance = dx.hypot(dy);
            let relative = wrap_angle(dy.atan2(dx) as f32 - heading);
            let attenuation = 1.0 / (1.0 + distance / self.config.light_scale);
            let visible = if self.line_of_sight(position, light.position) {
                1.0
            } else {
                0.0
            };
            let intensity = f64::from(light.intensity) * attenuation * visible;
            left += intensity * f64::from(eye_response(relative, EYE_OFFSET));
            right += intensity * f64::from(eye_response(relative, -EYE_OFFSET));
        }
        (clamp_unit_f64(left), clamp_unit_f64(right))
    }

    fn sample_odour(&self, position: [f64; 2]) -> f32 {
        let mut odour = 0.0f64;
        for source in &self.food {
            if source.amount <= 0.0 || source.max_amount <= 0.0 || source.odour_intensity <= 0.0 {
                continue;
            }
            let distance =
                (source.position[0] - position[0]).hypot(source.position[1] - position[1]);
            let attenuation = (-(distance / self.config.odour_scale)).exp();
            let visible = if self.line_of_sight(position, source.position) {
                1.0
            } else {
                ODOUR_THROUGH_WALL
            };
            odour += f64::from(source.odour_intensity)
                * f64::from(source.fraction())
                * attenuation
                * visible;
        }
        clamp_unit_f64(odour)
    }

    fn sample_touch(&self, position: [f64; 2]) -> f32 {
        let mut touch = proximity(
            self.config.bounds.distance_to_edge(position),
            self.config.touch_range,
        );
        for obstacle in &self.config.obstacles {
            touch = touch.max(proximity(
                obstacle.distance_to(position),
                self.config.touch_range,
            ));
        }
        for surface in &self.config.surfaces {
            touch = touch.max(proximity(
                surface.distance_to(position),
                surface.touch_range,
            ));
        }
        clamp_unit_f32(touch)
    }

    /// Whether a straight segment is clear of solid obstacles.
    fn line_of_sight(&self, from: [f64; 2], to: [f64; 2]) -> bool {
        for obstacle in &self.config.obstacles {
            // If the observer is inside an obstacle (should not happen after
            // collision), do not black out the whole world.
            if obstacle.contains(from) {
                continue;
            }
            if obstacle.blocks_segment(from, to) {
                return false;
            }
        }
        true
    }

    /// Resolve movement against bounds and obstacles.
    ///
    /// Returns the corrected position when the point had to be moved. The caller
    /// applies the position and may damp velocity; this method never changes
    /// heading or motor state.
    pub fn resolve(&self, position: [f64; 2]) -> Option<[f64; 2]> {
        if !position[0].is_finite() || !position[1].is_finite() {
            return None;
        }
        let mut point = self.config.bounds.clamp(position, self.config.body_radius);
        for obstacle in &self.config.obstacles {
            if let Some(pushed) = obstacle.push_out(point, self.config.body_radius) {
                point = pushed;
            }
        }
        point = self.config.bounds.clamp(point, self.config.body_radius);
        if (point[0] - position[0]).abs() > 1e-12 || (point[1] - position[1]).abs() > 1e-12 {
            Some(point)
        } else {
            None
        }
    }

    /// Offer food to a consumer at a body position.
    ///
    /// Each source within its contact radius offers `bite_rate * dt`, capped by
    /// its remaining amount. `accept` receives the offer and returns how much the
    /// consumer can take; only that amount leaves the world. The source that
    /// supplied the most food is reported with its position so the organism can
    /// form a memory.
    pub fn feed_at<F>(&mut self, position: [f64; 2], dt_s: f32, mut accept: F) -> Meal
    where
        F: FnMut(f32) -> f32,
    {
        let mut meal = Meal::default();
        if !position[0].is_finite() || !position[1].is_finite() || !dt_s.is_finite() || dt_s <= 0.0
        {
            return meal;
        }
        let mut best = 0.0f32;
        for (index, source) in self.food.iter_mut().enumerate() {
            if !source.is_available() {
                continue;
            }
            let distance =
                (position[0] - source.position[0]).hypot(position[1] - source.position[1]);
            if distance > source.radius {
                continue;
            }
            let offered = (source.bite_rate * dt_s).min(source.amount).max(0.0);
            if offered <= 0.0 {
                continue;
            }
            let accepted = accept(offered).clamp(0.0, offered);
            if accepted <= 0.0 {
                continue;
            }
            source.amount = (source.amount - accepted).max(0.0);
            meal.accepted += accepted;
            if accepted > best {
                best = accepted;
                meal.source = Some(index);
                meal.position = Some(source.position);
            }
        }
        meal
    }

    /// Snapshot of mutable world state.
    pub fn snapshot(&self) -> WorldSnapshot {
        WorldSnapshot {
            time_s: self.time_s,
            food_amounts: self.food.iter().map(|source| source.amount).collect(),
        }
    }

    /// Restore mutable world state from a snapshot.
    ///
    /// The snapshot must match the current number of food sources and every
    /// amount must fit inside its source's capacity.
    pub fn restore(&mut self, snapshot: &WorldSnapshot) -> Result<(), &'static str> {
        if !snapshot.time_s.is_finite() || snapshot.time_s < 0.0 {
            return Err("world snapshot time must be finite and non-negative");
        }
        if snapshot.food_amounts.len() != self.food.len() {
            return Err("world snapshot food count does not match");
        }
        for (source, &amount) in self.food.iter().zip(&snapshot.food_amounts) {
            if !amount.is_finite() || amount < 0.0 || amount > source.max_amount + 1e-6 {
                return Err("world snapshot food amount is out of range");
            }
        }
        self.time_s = snapshot.time_s;
        for (source, &amount) in self.food.iter_mut().zip(&snapshot.food_amounts) {
            source.amount = amount.clamp(0.0, source.max_amount);
        }
        Ok(())
    }
}

/// Mutable world state that can be saved with an organism.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldSnapshot {
    /// Elapsed simulated time, in seconds.
    pub time_s: f64,
    /// Food remaining per source, in food units.
    pub food_amounts: Vec<f32>,
}

fn eye_response(relative_angle: f32, eye_offset: f32) -> f32 {
    let delta = wrap_angle(relative_angle - eye_offset);
    (-(delta * delta) / (2.0 * EYE_SPREAD * EYE_SPREAD)).exp()
}

fn proximity(distance: f64, range: f64) -> f32 {
    if range <= 0.0 || !distance.is_finite() {
        0.0
    } else {
        clamp_unit_f64(1.0 - distance / range)
    }
}

fn clamp_unit_f32(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn clamp_unit_f64(value: f64) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

fn distance_point_segment_squared(point: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let apx = point[0] - a[0];
    let apy = point[1] - a[1];
    let length_squared = abx * abx + aby * aby;
    let t = if length_squared > 0.0 {
        ((apx * abx + apy * aby) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = point[0] - (a[0] + t * abx);
    let dy = point[1] - (a[1] + t * aby);
    dx * dx + dy * dy
}

fn segment_intersects_rect(
    a: [f64; 2],
    b: [f64; 2],
    centre: [f64; 2],
    half_extents: [f64; 2],
) -> bool {
    let min = [centre[0] - half_extents[0], centre[1] - half_extents[1]];
    let max = [centre[0] + half_extents[0], centre[1] + half_extents[1]];
    let direction = [b[0] - a[0], b[1] - a[1]];
    let mut t_min = 0.0f64;
    let mut t_max = 1.0f64;
    for axis in 0..2 {
        if direction[axis].abs() < 1e-12 {
            if a[axis] < min[axis] || a[axis] > max[axis] {
                return false;
            }
        } else {
            let inverse = 1.0 / direction[axis];
            let mut near = (min[axis] - a[axis]) * inverse;
            let mut far = (max[axis] - a[axis]) * inverse;
            if near > far {
                std::mem::swap(&mut near, &mut far);
            }
            t_min = t_min.max(near);
            t_max = t_max.min(far);
            if t_min > t_max {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare_world() -> WorldConfig {
        WorldConfig {
            bounds: Bounds::centred(1_000.0, 1_000.0),
            lights: Vec::new(),
            food: Vec::new(),
            obstacles: Vec::new(),
            surfaces: Vec::new(),
            light_scale: 400.0,
            odour_scale: 250.0,
            touch_range: 0.0,
            body_radius: 0.0,
        }
    }

    #[test]
    fn default_world_is_valid_and_deterministic() {
        let config = WorldConfig::default();
        assert!(config.validate().is_ok());
        let a = World::new(config.clone()).unwrap();
        let b = World::new(config).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.food().len(), 3);
        assert!(a.total_food() > 0.0);
        assert_eq!(a.time_s(), 0.0);
    }

    #[test]
    fn a_light_on_the_left_excites_the_left_eye_more() {
        let mut config = bare_world();
        config.lights = vec![LightSource::new([200.0, 80.0], 1.0)];
        let world = World::new(config).unwrap();
        let frame = world.sample([0.0, 0.0], 0.0);
        assert!(frame.vision_left > frame.vision_right);
        assert!(frame.vision_asymmetry() > 0.0);

        let mut config = bare_world();
        config.lights = vec![LightSource::new([200.0, -80.0], 1.0)];
        let world = World::new(config).unwrap();
        let frame = world.sample([0.0, 0.0], 0.0);
        assert!(frame.vision_right > frame.vision_left);
        assert!(frame.vision_asymmetry() < 0.0);
    }

    #[test]
    fn vision_and_odour_attenuate_with_distance() {
        let mut config = bare_world();
        config.lights = vec![LightSource::new([200.0, 150.0], 1.0)];
        config.food = vec![FoodSource::new(
            [200.0, 150.0],
            4.0,
            4.0,
            20.0,
            0.5,
            0.0,
            0.9,
        )];
        let world = World::new(config).unwrap();
        let near = world.sample([180.0, 130.0], 0.0);
        let far = world.sample([-500.0, -500.0], 0.0);
        assert!(near.vision_mean() > far.vision_mean());
        assert!(near.odour > far.odour);
    }

    #[test]
    fn an_obstacle_occludes_a_light() {
        let mut clear = bare_world();
        clear.lights = vec![LightSource::new([300.0, 0.0], 1.0)];
        let clear = World::new(clear).unwrap();
        let open = clear.sample([0.0, 0.0], 0.0);
        assert!(open.vision_mean() > 0.0);

        let mut blocked = bare_world();
        blocked.lights = vec![LightSource::new([300.0, 0.0], 1.0)];
        blocked.obstacles = vec![Obstacle::circle([150.0, 0.0], 40.0)];
        let blocked = World::new(blocked).unwrap();
        let hidden = blocked.sample([0.0, 0.0], 0.0);
        assert_eq!(hidden.vision_mean(), 0.0);
    }

    #[test]
    fn odour_tracks_remaining_food_and_sums_sources() {
        let source = FoodSource::new([100.0, 0.0], 4.0, 4.0, 20.0, 0.5, 0.0, 0.9);
        let mut config = bare_world();
        config.food = vec![source];
        let full = World::new(config.clone()).unwrap();
        let full_odour = full.sample([0.0, 0.0], 0.0).odour;

        config.food = vec![FoodSource {
            amount: 0.0,
            ..source
        }];
        let empty = World::new(config.clone()).unwrap();
        assert_eq!(empty.sample([0.0, 0.0], 0.0).odour, 0.0);

        config.food = vec![
            source,
            FoodSource::new([0.0, 100.0], 4.0, 4.0, 20.0, 0.5, 0.0, 0.9),
        ];
        let two = World::new(config).unwrap();
        assert!(two.sample([0.0, 0.0], 0.0).odour > full_odour);
    }

    #[test]
    fn a_wall_blocks_most_but_not_all_odour() {
        let food = FoodSource::new([300.0, 0.0], 4.0, 4.0, 20.0, 0.5, 0.0, 1.0);
        let mut open = bare_world();
        open.food = vec![food];
        let open = World::new(open).unwrap();

        let mut blocked = bare_world();
        blocked.food = vec![food];
        blocked.obstacles = vec![Obstacle::circle([150.0, 0.0], 40.0)];
        let blocked = World::new(blocked).unwrap();

        let open_odour = open.sample([0.0, 0.0], 0.0).odour;
        let blocked_odour = blocked.sample([0.0, 0.0], 0.0).odour;
        assert!(blocked_odour > 0.0);
        assert!(blocked_odour < open_odour);
    }

    #[test]
    fn touch_rises_near_boundaries_obstacles_and_surfaces() {
        let mut boundary = bare_world();
        boundary.bounds = Bounds::new(-100.0, 100.0, -100.0, 100.0);
        boundary.touch_range = 20.0;
        let boundary = World::new(boundary).unwrap();
        assert!(boundary.sample([95.0, 0.0], 0.0).touch > 0.0);
        assert_eq!(boundary.sample([0.0, 0.0], 0.0).touch, 0.0);

        let mut obstacle = bare_world();
        obstacle.obstacles = vec![Obstacle::circle([0.0, 0.0], 10.0)];
        obstacle.touch_range = 20.0;
        let obstacle = World::new(obstacle).unwrap();
        assert!(obstacle.sample([18.0, 0.0], 0.0).touch > 0.0);

        let mut surface = bare_world();
        surface.surfaces = vec![Surface::new([50.0, -50.0], [50.0, 50.0], 20.0)];
        let surface = World::new(surface).unwrap();
        assert!(surface.sample([45.0, 0.0], 0.0).touch > 0.0);
        assert_eq!(surface.sample([0.0, 0.0], 0.0).touch, 0.0);
    }

    #[test]
    fn food_depletes_and_regrows_toward_capacity() {
        let mut config = bare_world();
        config.food = vec![FoodSource::new([0.0, 0.0], 1.0, 2.0, 10.0, 1.0, 0.5, 1.0)];
        let mut world = World::new(config).unwrap();

        let meal = world.feed_at([0.0, 0.0], 1.0, |offered| offered);
        assert!((meal.accepted - 1.0).abs() < 1e-6);
        assert_eq!(meal.source, Some(0));
        assert_eq!(meal.position, Some([0.0, 0.0]));
        assert_eq!(world.food()[0].amount, 0.0);

        world.step(1.0);
        assert!((world.food()[0].amount - 0.5).abs() < 1e-6);
        world.step(10.0);
        assert!((world.food()[0].amount - 2.0).abs() < 1e-6);
        assert!((world.time_s() - 11.0).abs() < 1e-6);
    }

    #[test]
    fn feeding_outside_contact_or_without_capacity_leaves_food() {
        let mut config = bare_world();
        config.food = vec![FoodSource::new([0.0, 0.0], 1.0, 1.0, 10.0, 1.0, 0.0, 1.0)];
        let mut world = World::new(config).unwrap();
        assert_eq!(
            world.feed_at([50.0, 0.0], 1.0, |offered| offered).accepted,
            0.0
        );
        assert_eq!(world.food()[0].amount, 1.0);

        let meal = world.feed_at([0.0, 0.0], 1.0, |_| 0.0);
        assert_eq!(meal.accepted, 0.0);
        assert_eq!(world.food()[0].amount, 1.0);
    }

    #[test]
    fn collision_keeps_points_inside_bounds_and_out_of_obstacles() {
        let mut config = bare_world();
        config.bounds = Bounds::new(-50.0, 50.0, -50.0, 50.0);
        config.body_radius = 2.0;
        config.obstacles = vec![
            Obstacle::circle([0.0, 0.0], 10.0),
            Obstacle::rect([30.0, 30.0], [5.0, 5.0]),
        ];
        let world = World::new(config).unwrap();

        assert_eq!(world.resolve([100.0, 0.0]), Some([48.0, 0.0]));
        assert_eq!(world.resolve([5.0, 0.0]), Some([12.0, 0.0]));
        assert_eq!(world.resolve([0.0, 0.0]), Some([12.0, 0.0]));
        assert_eq!(world.resolve([30.0, 30.0]), Some([23.0, 30.0]));
        assert_eq!(world.resolve([-40.0, -40.0]), None);
    }

    #[test]
    fn world_snapshot_restores_food_and_time() {
        let mut config = bare_world();
        config.food = vec![FoodSource::new([0.0, 0.0], 2.0, 2.0, 10.0, 1.0, 0.0, 1.0)];
        let mut world = World::new(config).unwrap();
        world.feed_at([0.0, 0.0], 0.5, |offered| offered);
        world.step(2.0);
        let snapshot = world.snapshot();
        assert!((snapshot.food_amounts[0] - 1.5).abs() < 1e-6);

        world.feed_at([0.0, 0.0], 1.0, |offered| offered);
        world.step(1.0);
        assert!(world.total_food() < snapshot.food_amounts[0]);

        world.restore(&snapshot).unwrap();
        assert_eq!(world.snapshot(), snapshot);

        let mut bad = snapshot.clone();
        bad.food_amounts[0] = 99.0;
        assert!(world.restore(&bad).is_err());
        bad = snapshot.clone();
        bad.food_amounts.push(0.0);
        assert!(world.restore(&bad).is_err());
        bad = snapshot;
        bad.time_s = -1.0;
        assert!(world.restore(&bad).is_err());
    }

    #[test]
    fn sampled_frames_stay_in_the_unit_interval() {
        let mut config = bare_world();
        config.lights = vec![
            LightSource::new([10.0, 10.0], 100.0),
            LightSource::new([-10.0, -10.0], 100.0),
        ];
        config.food = vec![
            FoodSource::new([0.0, 0.0], 100.0, 100.0, 100.0, 1.0, 0.0, 100.0),
            FoodSource::new([1.0, 1.0], 100.0, 100.0, 100.0, 1.0, 0.0, 100.0),
        ];
        let world = World::new(config).unwrap();
        let frame = world.sample([0.0, 0.0], 0.0);
        for value in [
            frame.vision_left,
            frame.vision_right,
            frame.odour,
            frame.touch,
        ] {
            assert!((0.0..=1.0).contains(&value));
        }
    }

    #[test]
    fn invalid_world_configs_are_rejected() {
        let mut config = WorldConfig::default();
        assert!(config.validate().is_ok());

        config = WorldConfig::default();
        config.bounds = Bounds::new(10.0, -10.0, 0.0, 1.0);
        assert!(config.validate().is_err());

        config = WorldConfig::default();
        config.lights[0].intensity = -1.0;
        assert!(config.validate().is_err());

        config = WorldConfig::default();
        config.food[0].amount = 100.0;
        assert!(config.validate().is_err());

        config = WorldConfig::default();
        config.obstacles[0] = Obstacle::circle([0.0, 0.0], -5.0);
        assert!(config.validate().is_err());

        config = WorldConfig::default();
        config.surfaces[0].touch_range = f64::NAN;
        assert!(config.validate().is_err());

        config = WorldConfig::default();
        config.odour_scale = 0.0;
        assert!(config.validate().is_err());

        config = WorldConfig::default();
        config.body_radius = 1_000.0;
        assert!(config.validate().is_err());
    }

    #[test]
    fn empty_world_has_no_stimuli() {
        let config = WorldConfig::empty();
        assert!(config.validate().is_ok());
        let world = World::new(config).unwrap();
        assert_eq!(world.sample([0.0, 0.0], 0.0), SensorFrame::default());
        assert_eq!(world.total_food(), 0.0);
    }
}

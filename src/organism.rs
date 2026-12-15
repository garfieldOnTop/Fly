//! Organism: receptors, spiking brain, motor readout, body, survival, and world.
//!
//! The organism owns a nine-group spiking network, a filtered motor readout, a
//! [`Body`], slow survival physiology, and a phase-6 [`World`]. Each simulation
//! step is a closed loop:
//!
//! ```text
//! survival -> sensory/background gain
//! world -> receptor currents -> sensory neurons -> local/inhibitory/motor
//!       -> motor spikes -> filtered rates -> motor drive -> body motion
//!       -> collision and food contact -> activity -> hunger/energy/rest update
//! ```
//!
//! There is no scripted movement and no direct sensor-to-motor mapping. Sensors
//! inject current; the network decides what spikes; the body integrates only
//! the decoded motor rates. Survival state changes receptor gain and background
//! drive, not motor commands. The world supplies light, odour, touch, and food,
//! and it resolves collision against bounds and obstacles.

use std::ops::Range;

use crate::body::{Body, BodyConfig, MotorDrive, MotorRates};
use crate::brain::{
    GroupId, Network, NetworkError, NeuronKind, NeuronParams, RandomProjection, RewardConfig,
};
use crate::circuit::ProjectionReport;
use crate::memory::{MemoryRecall, SpatialMemoryConfig, SpatialMemoryState};
use crate::rng::Rng;
use crate::senses::{receptor_currents, ReceptorCurrents, SenseConfig, SensorFrame};
use crate::survival::{SurvivalConfig, SurvivalModulation, SurvivalState};
use crate::world::{World, WorldConfig};

/// Parameters for filtering motor spikes and decoding a drive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotorConfig {
    /// Time constant of the spike-rate filter, in ms.
    pub filter_tau_ms: f32,
    /// Forward-motor rate below which the body receives no thrust, in Hz.
    pub forward_threshold_hz: f32,
    /// Left/right rate below which a turn channel is ignored, in Hz.
    pub turn_threshold_hz: f32,
}

impl Default for MotorConfig {
    fn default() -> Self {
        Self {
            filter_tau_ms: 100.0,
            forward_threshold_hz: 1.0,
            turn_threshold_hz: 0.5,
        }
    }
}

impl MotorConfig {
    /// Check that filter and threshold values are usable.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.filter_tau_ms.is_finite() || self.filter_tau_ms <= 0.0 {
            return Err("filter_tau_ms must be finite and positive");
        }
        for (name, value) in [
            ("forward_threshold_hz", self.forward_threshold_hz),
            ("turn_threshold_hz", self.turn_threshold_hz),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(match name {
                    "forward_threshold_hz" => {
                        "forward_threshold_hz must be finite and non-negative"
                    }
                    _ => "turn_threshold_hz must be finite and non-negative",
                });
            }
        }
        Ok(())
    }
}

/// Fixed external drive used to keep the organism's network active.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrganismDriveConfig {
    /// Tonic current on local excitatory neurons, in mV.
    pub local_tonic_mv: f32,
    /// Tonic current on inhibitory neurons, in mV.
    pub inhibitory_tonic_mv: f32,
    /// Tonic current on motor neurons, in mV.
    pub motor_tonic_mv: f32,
    /// Amplitude of ambient pulses delivered to local neurons, in mV.
    pub background_kick_mv: f32,
    /// Poisson event rate used to generate ambient pulses, in Hz per draw.
    pub background_hz: f32,
}

impl Default for OrganismDriveConfig {
    fn default() -> Self {
        Self {
            // Slightly above rheobase (15 mV) so the local population keeps a
            // low, self-sustaining background rate; inhibition then shapes it.
            local_tonic_mv: 16.0,
            inhibitory_tonic_mv: 2.0,
            // Below rheobase, so motor cells fire mainly when the local
            // population drives them.
            motor_tonic_mv: 3.0,
            background_kick_mv: 60.0,
            background_hz: 40.0,
        }
    }
}

impl OrganismDriveConfig {
    /// Check that currents are finite and rates are non-negative.
    pub fn validate(&self) -> Result<(), &'static str> {
        for (name, value) in [
            ("local_tonic_mv", self.local_tonic_mv),
            ("inhibitory_tonic_mv", self.inhibitory_tonic_mv),
            ("motor_tonic_mv", self.motor_tonic_mv),
            ("background_kick_mv", self.background_kick_mv),
            ("background_hz", self.background_hz),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(match name {
                    "local_tonic_mv" => "local_tonic_mv must be finite and non-negative",
                    "inhibitory_tonic_mv" => "inhibitory_tonic_mv must be finite and non-negative",
                    "motor_tonic_mv" => "motor_tonic_mv must be finite and non-negative",
                    "background_kick_mv" => "background_kick_mv must be finite and non-negative",
                    _ => "background_hz must be finite and non-negative",
                });
            }
        }
        Ok(())
    }
}

/// Configuration for [`build_organism`].
#[derive(Clone, Debug, PartialEq)]
pub struct OrganismConfig {
    /// Total neuron count, including receptors, interneurons, and motor cells.
    pub neurons: usize,
    /// Simulation timestep in ms.
    pub dt_ms: f32,
    /// Deterministic wiring and ambient-noise seed.
    pub seed: u64,
    /// Whether STDP starts enabled.
    pub plasticity: bool,
    /// Body physics.
    pub body: BodyConfig,
    /// Receptor encoding.
    pub senses: SenseConfig,
    /// Motor filtering and decoding.
    pub motor: MotorConfig,
    /// Internal drive.
    pub drive: OrganismDriveConfig,
    /// Slow survival physiology.
    pub survival: SurvivalConfig,
    /// Reward modulation of plasticity.
    pub reward: RewardConfig,
    /// Spatial food memory.
    pub memory: SpatialMemoryConfig,
    /// Phase-6 environment: bounds, lights, food, obstacles, and surfaces.
    pub world: WorldConfig,
}

impl OrganismConfig {
    /// A standard organism configuration.
    pub fn new(neurons: usize) -> Self {
        Self {
            neurons,
            dt_ms: 0.25,
            seed: 42,
            plasticity: true,
            body: BodyConfig::default(),
            senses: SenseConfig::default(),
            motor: MotorConfig::default(),
            drive: OrganismDriveConfig::default(),
            survival: SurvivalConfig::default(),
            reward: RewardConfig::default(),
            memory: SpatialMemoryConfig::default(),
            world: WorldConfig::default(),
        }
    }

    /// Validate the configuration before building.
    pub fn validate(&self) -> Result<(), NetworkError> {
        if self.neurons < 20 {
            return Err(NetworkError::InvalidProjection(
                "an organism needs at least 20 neurons",
            ));
        }
        self.body
            .validate()
            .map_err(NetworkError::InvalidProjection)?;
        self.senses
            .validate()
            .map_err(NetworkError::InvalidProjection)?;
        self.motor
            .validate()
            .map_err(NetworkError::InvalidProjection)?;
        self.drive
            .validate()
            .map_err(NetworkError::InvalidProjection)?;
        self.survival
            .validate()
            .map_err(NetworkError::InvalidProjection)?;
        self.reward
            .validate()
            .map_err(NetworkError::InvalidProjection)?;
        self.memory
            .validate()
            .map_err(NetworkError::InvalidProjection)?;
        self.world
            .validate()
            .map_err(NetworkError::InvalidProjection)?;
        Ok(())
    }
}

/// Receptor group ids and their neuron ranges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceptorGroups {
    /// Left visual receptor pool.
    pub vision_left: GroupId,
    /// Right visual receptor pool.
    pub vision_right: GroupId,
    /// Odour receptor pool.
    pub odour: GroupId,
    /// Touch receptor pool.
    pub touch: GroupId,
    /// Left visual neuron range.
    pub vision_left_range: Range<usize>,
    /// Right visual neuron range.
    pub vision_right_range: Range<usize>,
    /// Odour neuron range.
    pub odour_range: Range<usize>,
    /// Touch neuron range.
    pub touch_range: Range<usize>,
}

/// Motor group ids and their neuron ranges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MotorGroups {
    /// Forward motor pool.
    pub forward: GroupId,
    /// Left-turn motor pool.
    pub left: GroupId,
    /// Right-turn motor pool.
    pub right: GroupId,
    /// Forward motor neuron range.
    pub forward_range: Range<usize>,
    /// Left-turn neuron range.
    pub left_range: Range<usize>,
    /// Right-turn neuron range.
    pub right_range: Range<usize>,
}

/// Exponential filter that converts motor spikes to mean firing rates.
///
/// Each channel's rate is the mean per-neuron rate of its motor pool, so the
/// same thresholds work at every circuit size.
#[derive(Clone, Debug)]
pub struct MotorReadout {
    tau_ms: f32,
    rates: [f32; 3],
    per_spike_hz: [f32; 3],
}

impl MotorReadout {
    /// Create a readout for three motor pools.
    ///
    /// # Panics
    ///
    /// Panics if `tau_ms` is not positive or any pool is empty.
    pub fn new(tau_ms: f32, sizes: [usize; 3]) -> Self {
        assert!(
            tau_ms.is_finite() && tau_ms > 0.0,
            "tau_ms must be positive"
        );
        assert!(
            sizes.iter().all(|&size| size > 0),
            "motor pools must be non-empty"
        );
        let per_spike_hz = [
            1000.0 / (tau_ms * sizes[0] as f32),
            1000.0 / (tau_ms * sizes[1] as f32),
            1000.0 / (tau_ms * sizes[2] as f32),
        ];
        Self {
            tau_ms,
            rates: [0.0; 3],
            per_spike_hz,
        }
    }

    /// Decay all rates and add this step's spikes.
    pub fn update(&mut self, spikes: &[u32], groups: &MotorGroups, dt_ms: f32) {
        let decay = (-dt_ms / self.tau_ms).exp();
        for rate in &mut self.rates {
            *rate *= decay;
        }
        for &spike in spikes {
            let spike = spike as usize;
            if groups.forward_range.contains(&spike) {
                self.rates[0] += self.per_spike_hz[0];
            } else if groups.left_range.contains(&spike) {
                self.rates[1] += self.per_spike_hz[1];
            } else if groups.right_range.contains(&spike) {
                self.rates[2] += self.per_spike_hz[2];
            }
        }
    }

    /// Current filtered motor rates.
    pub fn rates(&self) -> MotorRates {
        MotorRates {
            forward_hz: self.rates[0],
            left_hz: self.rates[1],
            right_hz: self.rates[2],
        }
    }

    /// Raw filter state, used by the phase-7 save format.
    pub(crate) fn raw_rates(&self) -> [f32; 3] {
        self.rates
    }

    /// Restore raw filter state after rebuilding the organism.
    pub(crate) fn restore_rates(&mut self, rates: [f32; 3]) -> Result<(), &'static str> {
        if !rates.iter().all(|value| value.is_finite() && *value >= 0.0) {
            return Err("motor readout rates must be finite and non-negative");
        }
        self.rates = rates;
        Ok(())
    }

    /// Clear the filter state.
    pub fn reset(&mut self) {
        self.rates = [0.0; 3];
    }
}

/// Convert filtered motor rates to a body drive.
pub fn decode_motor(rates: MotorRates, config: &MotorConfig) -> MotorDrive {
    let forward_hz = (rates.forward_hz - config.forward_threshold_hz).max(0.0);
    let left_hz = (rates.left_hz - config.turn_threshold_hz).max(0.0);
    let right_hz = (rates.right_hz - config.turn_threshold_hz).max(0.0);
    MotorDrive {
        forward_hz,
        // The left motor pool turns the body counter-clockwise (positive
        // heading), so left-minus-right is the body's turn command.
        turn_hz: left_hz - right_hz,
    }
}

/// A complete organism with body, sensors, and survival.
#[derive(Debug)]
pub struct Organism {
    /// Spiking network.
    pub network: Network,
    /// Receptor groups.
    pub receptors: ReceptorGroups,
    /// Motor groups.
    pub motors: MotorGroups,
    /// Body state.
    pub body: Body,
    /// Live environment owned by this organism.
    pub world: World,
    /// Motor spike filter and readout.
    pub readout: MotorReadout,
    /// Wiring report.
    pub projections: Vec<ProjectionReport>,
    /// Configuration used to build the organism.
    pub config: OrganismConfig,
    /// Most recent sensor frame.
    pub last_frame: SensorFrame,
    /// Most recent filtered motor rates.
    pub last_rates: MotorRates,
    /// Most recent body drive.
    pub last_drive: MotorDrive,
    /// Most recent receptor currents.
    pub last_currents: ReceptorCurrents,
    /// Slow survival state.
    pub survival: SurvivalState,
    /// Remembered food location.
    pub memory: SpatialMemoryState,
    /// Whether collision corrected the body during the most recent step.
    pub last_collision: bool,
    /// Input-side modulation derived from survival state for this step.
    pub last_modulation: SurvivalModulation,
    /// Memory recall currents added during the most recent step.
    pub last_memory_recall: MemoryRecall,
    /// Food ingested during the most recent step, in food units.
    pub last_food_consumed: f32,
    /// Reward applied during the most recent step.
    pub last_reward: f32,
    background_draws: usize,
}

impl Organism {
    /// Total neuron count.
    pub fn neurons(&self) -> usize {
        self.network.neurons()
    }

    /// Total synapse count.
    pub fn synapses(&self) -> usize {
        self.network.synapse_count()
    }

    /// Number of ambient-noise draws per step.
    pub(crate) fn background_draws(&self) -> usize {
        self.background_draws
    }

    /// Restore the ambient-noise draw count after rebuilding the organism.
    pub(crate) fn restore_background_draws(&mut self, draws: usize) -> Result<(), &'static str> {
        if draws == 0 {
            return Err("background draw count must be positive");
        }
        self.background_draws = draws;
        Ok(())
    }

    /// Apply receptor currents for one frame.
    ///
    /// `frame` is the effective receptor input. [`Organism::step`] applies the
    /// current survival gain before calling this; callers that inject a frame
    /// directly bypass that gain on purpose.
    pub fn apply_senses(&mut self, frame: &SensorFrame) -> Result<(), NetworkError> {
        let currents = receptor_currents(frame, &self.config.senses);
        self.last_currents = currents;
        self.network.add_external_current_range(
            self.receptors.vision_left_range.clone(),
            currents.vision_left_mv,
        )?;
        self.network.add_external_current_range(
            self.receptors.vision_right_range.clone(),
            currents.vision_right_mv,
        )?;
        self.network
            .add_external_current_range(self.receptors.odour_range.clone(), currents.odour_mv)?;
        self.network
            .add_external_current_range(self.receptors.touch_range.clone(), currents.touch_mv)?;
        Ok(())
    }

    /// Add remembered-food currents to the visual receptor pools.
    ///
    /// Recall is a sensory input: it biases what the eyes report, and the
    /// network still decides what to do. This runs after the scene receptors so
    /// the two inputs add.
    pub fn apply_memory_recall(&mut self) -> Result<(), NetworkError> {
        let recall = self.memory.recall(self.body.position(), self.body.heading);
        self.last_memory_recall = recall;
        if recall.left_mv > 0.0 {
            self.network.add_external_current_range(
                self.receptors.vision_left_range.clone(),
                recall.left_mv,
            )?;
        }
        if recall.right_mv > 0.0 {
            self.network.add_external_current_range(
                self.receptors.vision_right_range.clone(),
                recall.right_mv,
            )?;
        }
        Ok(())
    }

    /// Advance the closed loop by one simulation step.
    ///
    /// Survival state sets input-side gains, the world is sampled from the
    /// current body pose, memory recall biases the visual pools, and the network
    /// steps. Motor spikes from this step are filtered, decoded, and integrated
    /// into the body. Collision then resolves the new position against bounds and
    /// obstacles. Feeding happens on contact with any food source and raises the
    /// reward trace; resting also raises it. Hunger, energy, and rest update from
    /// this step's activity, food regrows, and memory decays or consolidates
    /// depending on whether the fly is resting.
    pub fn step(&mut self, rng: &mut Rng) -> Result<(), NetworkError> {
        let modulation = self.survival.modulation();
        self.last_modulation = modulation;
        self.last_reward = 0.0;

        let frame = self.world.sample(self.body.position(), self.body.heading);
        self.last_frame = frame;
        self.apply_senses(&modulation.apply(frame))?;
        self.apply_memory_recall()?;
        self.apply_background(rng, modulation.background_gain)?;

        self.network.step();

        let dt_ms = self.network.dt_ms();
        self.readout
            .update(self.network.last_spikes(), &self.motors, dt_ms);
        self.last_rates = self.readout.rates();
        self.last_drive = decode_motor(self.last_rates, &self.config.motor);
        self.body.step(self.last_drive, dt_ms / 1000.0);

        self.last_collision = false;
        if let Some(position) = self.world.resolve(self.body.position()) {
            self.body.x = position[0];
            self.body.y = position[1];
            // Collision removes kinetic energy but never changes heading or
            // writes a motor command. The brain must drive the body away.
            self.body.speed *= 0.25;
            self.body.turn_rate *= 0.5;
            self.last_collision = true;
        }

        let dt_s = dt_ms / 1000.0;
        self.try_feed(dt_s);
        self.world.step(dt_s);
        self.survival.update(dt_s, body_activity(&self.body));

        if self.survival.resting {
            let reward = self.config.reward.rest_reward_per_s * dt_s;
            self.raise_reward(reward);
        }
        self.memory.update(dt_s, self.survival.resting);
        Ok(())
    }

    /// Eat from every food source in contact.
    ///
    /// The world caps each offer by its bite rate and remaining amount, and
    /// [`SurvivalState::feed`] caps the total by gut capacity. Feeding also
    /// raises the reward trace and encodes the best source's position into
    /// spatial memory. Returns the amount ingested this call, in food units.
    pub fn try_feed(&mut self, dt_s: f32) -> f32 {
        self.last_food_consumed = 0.0;
        let position = self.body.position();
        let (world, survival) = (&mut self.world, &mut self.survival);
        let meal = world.feed_at(position, dt_s, |offered| survival.feed(offered));
        self.last_food_consumed = meal.accepted;
        if meal.accepted > 0.0 {
            let reward = self.config.reward.food_reward_per_unit * meal.accepted;
            self.raise_reward(reward);
            if let Some(position) = meal.position {
                self.memory.remember(position);
            }
        }
        meal.accepted
    }

    /// Raise the reward trace and record only the amount the network actually
    /// applied.
    ///
    /// [`Network::apply_reward`] returns the new trace, not the applied amount,
    /// so the increase is measured around the call. When reward is disabled or
    /// the trace is already saturated, nothing is reported.
    fn raise_reward(&mut self, reward: f32) {
        if !reward.is_finite() || reward <= 0.0 {
            return;
        }
        let before = self.network.reward_trace();
        let after = self.network.apply_reward(reward);
        self.last_reward += (after - before).max(0.0);
    }

    /// Apply one step of ambient drive.
    ///
    /// Tonic currents bias the processing, inhibitory, and motor populations;
    /// random Poisson kicks target the local excitatory pool. [`Organism::step`]
    /// calls this after the receptor currents and before the network step, so a
    /// caller that replays the step sequence (for profiling) can time it
    /// separately. `background_gain` is normally
    /// [`SurvivalModulation::background_gain`].
    pub fn apply_background(
        &mut self,
        rng: &mut Rng,
        background_gain: f32,
    ) -> Result<(), NetworkError> {
        let gain = if background_gain.is_finite() {
            background_gain.max(0.0)
        } else {
            1.0
        };
        // Tonic drive. Receptors receive their own sensor currents, so only
        // the processing and motor populations get this extra bias.
        let local = self.network.group_id("local").expect("built above");
        let inhibitory = self.network.group_id("inhibitory").expect("built above");
        let (local_start, local_len) = {
            let group = self.network.group(local).expect("built above");
            (group.start, group.len())
        };
        let inhibitory_range = self.network.group(inhibitory).expect("built above").range();
        self.network.add_external_current_range(
            local_start..local_start + local_len,
            self.config.drive.local_tonic_mv * gain,
        )?;
        self.network.add_external_current_range(
            inhibitory_range,
            self.config.drive.inhibitory_tonic_mv * gain,
        )?;
        for range in [
            self.motors.forward_range.clone(),
            self.motors.left_range.clone(),
            self.motors.right_range.clone(),
        ] {
            self.network
                .add_external_current_range(range, self.config.drive.motor_tonic_mv * gain)?;
        }

        let probability = self.config.drive.background_hz * self.network.dt_ms() / 1000.0;
        for _ in 0..self.background_draws {
            let target = local_start + rng.range_usize(0, local_len - 1);
            if rng.chance(probability) {
                self.network
                    .add_input_pulse(target, self.config.drive.background_kick_mv * gain)?;
            }
        }
        Ok(())
    }
}

/// Build an organism with body, senses, and survival.
///
/// Group shares are fixed: 6% left vision, 6% right vision, 4% odour, 4% touch,
/// 48% local excitatory, 20% inhibitory, and 4% for each of three motor pools.
/// The remainder goes to the local population, so sizes stay exact after
/// rounding. Projection probabilities scale by `100 / N` like the phase-2
/// circuit.
pub fn build_organism(config: &OrganismConfig) -> Result<Organism, NetworkError> {
    config.validate()?;

    let vision_left_count = share(config.neurons, 6);
    let vision_right_count = share(config.neurons, 6);
    let odour_count = share(config.neurons, 4);
    let touch_count = share(config.neurons, 4);
    let inhibitory_count = share(config.neurons, 20);
    let forward_count = share(config.neurons, 4);
    let left_count = share(config.neurons, 4);
    let right_count = share(config.neurons, 4);
    let reserved = vision_left_count
        + vision_right_count
        + odour_count
        + touch_count
        + inhibitory_count
        + forward_count
        + left_count
        + right_count;
    if reserved >= config.neurons {
        return Err(NetworkError::InvalidProjection(
            "not enough neurons left for the local group",
        ));
    }
    let local_count = config.neurons - reserved;

    let mut network = Network::new(config.dt_ms, 64)?;
    network.set_learning_enabled(config.plasticity);
    network.set_reward_params(config.reward)?;

    let excitatory = NeuronParams::default();
    let inhibitory = NeuronParams::fast_inhibitory();
    let motor_params = NeuronParams {
        v_threshold: -54.0,
        tau_m: 15.0,
        ..NeuronParams::default()
    };

    let vision_left = network.add_group(
        "vision_left",
        vision_left_count,
        NeuronKind::Excitatory,
        excitatory,
    )?;
    let vision_right = network.add_group(
        "vision_right",
        vision_right_count,
        NeuronKind::Excitatory,
        excitatory,
    )?;
    let odour = network.add_group("odour", odour_count, NeuronKind::Excitatory, excitatory)?;
    let touch = network.add_group("touch", touch_count, NeuronKind::Excitatory, excitatory)?;
    let local = network.add_group("local", local_count, NeuronKind::Excitatory, excitatory)?;
    let inhibitory = network.add_group(
        "inhibitory",
        inhibitory_count,
        NeuronKind::Inhibitory,
        inhibitory,
    )?;
    let motor_forward = network.add_group(
        "motor_forward",
        forward_count,
        NeuronKind::Excitatory,
        motor_params,
    )?;
    let motor_left = network.add_group(
        "motor_left",
        left_count,
        NeuronKind::Excitatory,
        motor_params,
    )?;
    let motor_right = network.add_group(
        "motor_right",
        right_count,
        NeuronKind::Excitatory,
        motor_params,
    )?;

    let range = |id: GroupId| network.group(id).expect("just added").range();
    let vision_left_range = range(vision_left);
    let vision_right_range = range(vision_right);
    let odour_range = range(odour);
    let touch_range = range(touch);
    let forward_range = range(motor_forward);
    let left_range = range(motor_left);
    let right_range = range(motor_right);

    let scale = (100.0 / config.neurons as f32).min(1.0);
    let mut rng = Rng::new(config.seed);
    let mut projections = Vec::with_capacity(32);

    let mut wire = |name: &'static str,
                    pre: GroupId,
                    post: GroupId,
                    probability: f32,
                    weight_mean: f32,
                    weight_jitter: f32,
                    delay_min_steps: u16,
                    delay_max_steps: u16|
     -> Result<(), NetworkError> {
        let synapses = network.connect_random(
            pre,
            post,
            RandomProjection {
                probability,
                weight_mean,
                weight_jitter,
                delay_min_steps,
                delay_max_steps,
            },
            &mut rng,
        )?;
        projections.push(ProjectionReport { name, synapses });
        Ok(())
    };

    // Every receptor pool feeds the local and inhibitory populations.
    wire(
        "vision_left -> local",
        vision_left,
        local,
        0.35 * scale,
        8.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "vision_right -> local",
        vision_right,
        local,
        0.35 * scale,
        8.0,
        2.0,
        1,
        6,
    )?;
    wire("odour -> local", odour, local, 0.35 * scale, 8.0, 2.0, 1, 6)?;
    wire("touch -> local", touch, local, 0.35 * scale, 8.0, 2.0, 1, 6)?;
    wire(
        "vision_left -> inhibitory",
        vision_left,
        inhibitory,
        0.25 * scale,
        8.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "vision_right -> inhibitory",
        vision_right,
        inhibitory,
        0.25 * scale,
        8.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "odour -> inhibitory",
        odour,
        inhibitory,
        0.25 * scale,
        8.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "touch -> inhibitory",
        touch,
        inhibitory,
        0.25 * scale,
        8.0,
        2.0,
        1,
        6,
    )?;

    // Recurrent excitatory and feedback inhibitory circuitry.
    wire("local -> local", local, local, 0.18 * scale, 6.0, 1.5, 1, 8)?;
    wire(
        "local -> inhibitory",
        local,
        inhibitory,
        0.30 * scale,
        8.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "inhibitory -> local",
        inhibitory,
        local,
        0.32 * scale,
        28.0,
        6.0,
        1,
        4,
    )?;
    wire(
        "inhibitory -> inhibitory",
        inhibitory,
        inhibitory,
        0.08 * scale,
        16.0,
        4.0,
        1,
        4,
    )?;

    // Motor readout. Local activity is the main drive; the direct receptor
    // projections below add a fast sensor-to-motor path.
    wire(
        "local -> motor_forward",
        local,
        motor_forward,
        0.20 * scale,
        5.0,
        2.0,
        1,
        8,
    )?;
    wire(
        "local -> motor_left",
        local,
        motor_left,
        0.20 * scale,
        5.0,
        2.0,
        1,
        8,
    )?;
    wire(
        "local -> motor_right",
        local,
        motor_right,
        0.20 * scale,
        5.0,
        2.0,
        1,
        8,
    )?;

    // Direct receptor projections give the network a fast sensor-to-motor
    // path. Vision is lateralised: the left eye excites the left-turn pool
    // more than the right pole, so a light to the body's left produces a left
    // turn (positive phototaxis). Odour and touch only throttle forward.
    wire(
        "vision_left -> motor_forward",
        vision_left,
        motor_forward,
        0.25 * scale,
        12.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "vision_left -> motor_left",
        vision_left,
        motor_left,
        0.30 * scale,
        12.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "vision_left -> motor_right",
        vision_left,
        motor_right,
        0.05 * scale,
        12.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "vision_right -> motor_forward",
        vision_right,
        motor_forward,
        0.25 * scale,
        12.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "vision_right -> motor_left",
        vision_right,
        motor_left,
        0.05 * scale,
        12.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "vision_right -> motor_right",
        vision_right,
        motor_right,
        0.30 * scale,
        12.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "odour -> motor_forward",
        odour,
        motor_forward,
        0.25 * scale,
        12.0,
        2.0,
        1,
        6,
    )?;
    wire(
        "touch -> motor_forward",
        touch,
        motor_forward,
        0.25 * scale,
        8.0,
        1.5,
        1,
        6,
    )?;

    network.finalize();

    let background_draws = local_count.div_ceil(21).max(1);
    let body = Body::new(config.body);
    let readout = MotorReadout::new(
        config.motor.filter_tau_ms,
        [forward_range.len(), left_range.len(), right_range.len()],
    );
    let world = World::new(config.world.clone()).map_err(NetworkError::InvalidProjection)?;
    let last_frame = world.sample(body.position(), body.heading);
    let survival = SurvivalState::new(config.survival);
    let last_modulation = survival.modulation();
    let memory = SpatialMemoryState::new(config.memory);

    Ok(Organism {
        network,
        receptors: ReceptorGroups {
            vision_left,
            vision_right,
            odour,
            touch,
            vision_left_range,
            vision_right_range,
            odour_range,
            touch_range,
        },
        motors: MotorGroups {
            forward: motor_forward,
            left: motor_left,
            right: motor_right,
            forward_range,
            left_range,
            right_range,
        },
        body,
        world,
        readout,
        projections,
        config: config.clone(),
        last_frame,
        last_rates: MotorRates::default(),
        last_drive: MotorDrive::default(),
        last_currents: ReceptorCurrents::default(),
        survival,
        memory,
        last_collision: false,
        last_modulation,
        last_memory_recall: MemoryRecall::default(),
        last_food_consumed: 0.0,
        last_reward: 0.0,
        background_draws,
    })
}

fn share(neurons: usize, percent: usize) -> usize {
    ((neurons * percent + 50) / 100).max(1)
}

/// Normalised movement activity in `[0, 1]` from the body state.
fn body_activity(body: &Body) -> f32 {
    let speed = if body.config.max_speed > 0.0 {
        (body.speed / body.config.max_speed).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let turn = if body.config.max_turn_rate > 0.0 {
        (body.turn_rate.abs() / body.config.max_turn_rate).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (0.75 * speed + 0.25 * turn).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Bounds, FoodSource, LightSource};

    fn group_motor_ranges() -> MotorGroups {
        MotorGroups {
            forward: 0,
            left: 1,
            right: 2,
            forward_range: 0..4,
            left_range: 4..8,
            right_range: 8..12,
        }
    }

    #[test]
    fn motor_readout_normalises_by_pool_size() {
        let mut readout = MotorReadout::new(100.0, [4, 4, 4]);
        let groups = group_motor_ranges();
        let mut sum = 0.0;
        let mut count = 0;
        for step in 0..1_000 {
            let spikes: &[u32] = if step % 100 == 0 { &[0, 1, 2, 3] } else { &[] };
            readout.update(spikes, &groups, 1.0);
            if step >= 900 {
                sum += readout.rates().forward_hz;
                count += 1;
            }
        }
        let mean = sum / count as f32;
        assert!((mean - 10.0).abs() < 0.5, "mean forward = {mean}");
        assert_eq!(readout.rates().left_hz, 0.0);
        assert_eq!(readout.rates().right_hz, 0.0);
    }

    #[test]
    fn motor_readout_separates_left_and_right() {
        let mut readout = MotorReadout::new(100.0, [1, 1, 1]);
        let groups = MotorGroups {
            forward: 0,
            left: 1,
            right: 2,
            forward_range: 0..1,
            left_range: 1..2,
            right_range: 2..3,
        };
        readout.update(&[2], &groups, 1.0);
        assert!(readout.rates().right_hz > 0.0);
        assert_eq!(readout.rates().left_hz, 0.0);
    }

    #[test]
    fn decoding_subtracts_thresholds_and_turns_towards_the_higher_side() {
        let config = MotorConfig::default();
        // Left pool higher: positive (counter-clockwise) turn.
        let drive = decode_motor(
            MotorRates {
                forward_hz: 6.0,
                left_hz: 2.0,
                right_hz: 5.0,
            },
            &config,
        );
        assert!((drive.forward_hz - 5.0).abs() < 1e-6);
        assert!(drive.turn_hz < 0.0);

        // Right pool higher: negative (clockwise) turn.
        let drive = decode_motor(
            MotorRates {
                forward_hz: 0.0,
                left_hz: 5.0,
                right_hz: 2.0,
            },
            &config,
        );
        assert_eq!(drive.forward_hz, 0.0);
        assert!(drive.turn_hz > 0.0);
    }

    #[test]
    fn organism_groups_cover_every_neuron() {
        for neurons in [100, 1_000] {
            let organism = build_organism(&OrganismConfig::new(neurons)).unwrap();
            assert_eq!(organism.neurons(), neurons);
            let covered: usize = organism
                .network
                .groups()
                .iter()
                .map(|group| group.len())
                .sum();
            assert_eq!(covered, neurons);
            assert!(organism.synapses() > 0);
            let reported: usize = organism.projections.iter().map(|p| p.synapses).sum();
            assert_eq!(reported, organism.synapses());
        }
    }

    #[test]
    fn same_seed_builds_the_same_organism() {
        let a = build_organism(&OrganismConfig::new(100)).unwrap();
        let b = build_organism(&OrganismConfig::new(100)).unwrap();
        assert_eq!(a.network.synapses(), b.network.synapses());
        assert_eq!(a.projections, b.projections);
        assert_eq!(a.body, b.body);
        assert_eq!(a.receptors, b.receptors);
    }

    #[test]
    fn receptor_currents_reach_the_right_pools() {
        let mut organism = build_organism(&OrganismConfig::new(100)).unwrap();
        let frame = SensorFrame {
            vision_left: 1.0,
            vision_right: 0.0,
            odour: 0.5,
            touch: 0.25,
        };
        organism.apply_senses(&frame).unwrap();
        for neuron in organism.receptors.vision_left_range.clone() {
            assert!(
                organism.network.external_current(neuron).unwrap()
                    > organism
                        .network
                        .external_current(organism.receptors.vision_right_range.start)
                        .unwrap()
            );
        }
        let odour = organism.receptors.odour_range.start;
        assert!((organism.network.external_current(odour).unwrap() - 18.0).abs() < 1e-5);
    }

    #[test]
    fn motor_spikes_move_the_body() {
        let mut organism = build_organism(&OrganismConfig::new(100)).unwrap();
        let start = organism.body.position();
        let mut rng = Rng::new(1);
        for _ in 0..2_000 {
            for neuron in organism.motors.forward_range.clone() {
                organism.network.add_external_current(neuron, 80.0).unwrap();
            }
            organism.step(&mut rng).unwrap();
        }
        assert!(organism.body.distance_travelled > 0.1);
        assert_ne!(organism.body.position(), start);
    }

    #[test]
    fn closed_loop_is_deterministic_for_a_seed() {
        let mut a = build_organism(&OrganismConfig::new(100)).unwrap();
        let mut b = build_organism(&OrganismConfig::new(100)).unwrap();
        let mut rng_a = Rng::new(99);
        let mut rng_b = Rng::new(99);
        for _ in 0..1_000 {
            a.step(&mut rng_a).unwrap();
            b.step(&mut rng_b).unwrap();
        }
        assert_eq!(a.body.position(), b.body.position());
        assert_eq!(a.body.heading, b.body.heading);
        assert_eq!(a.last_rates, b.last_rates);
        assert_eq!(a.network.total_spikes(), b.network.total_spikes());
    }

    #[test]
    fn a_side_light_biases_turning_toward_it() {
        let steering = |light: [f64; 2]| {
            let mut config = OrganismConfig::new(1_000);
            config.plasticity = false;
            config.world = WorldConfig::empty();
            config.world.lights = vec![LightSource::new(light, 1.0)];
            let mut organism = build_organism(&config).unwrap();
            let mut rng = Rng::new(11);
            let mut turn = 0.0f64;
            for _ in 0..6_000 {
                organism.step(&mut rng).unwrap();
                turn += f64::from(organism.last_drive.turn_hz);
            }
            turn
        };

        let left = steering([300.0, 150.0]);
        let right = steering([300.0, -150.0]);
        assert!(left > 0.0, "light on the left should turn left, got {left}");
        assert!(
            right < 0.0,
            "light on the right should turn right, got {right}"
        );
    }

    #[test]
    fn food_contact_feeds_only_inside_the_source_radius() {
        let mut organism = build_organism(&OrganismConfig::new(100)).unwrap();
        let source = organism.world.food()[0];
        let hunger = organism.survival.hunger;

        organism.body.x = source.position[0] + source.radius + 1.0;
        organism.body.y = source.position[1];
        assert_eq!(organism.try_feed(0.1), 0.0);
        assert_eq!(organism.world.food()[0].amount, source.amount);

        organism.body.x = source.position[0];
        organism.body.y = source.position[1];
        let eaten = organism.try_feed(0.1);
        assert!(eaten > 0.0);
        assert!(organism.world.food()[0].amount < source.amount);
        assert!(organism.survival.food_eaten > 0.0);
        assert!(organism.survival.hunger < hunger);
        assert!(organism.survival.gut > 0.0);

        // A full gut accepts nothing, so food stays in the source.
        organism.survival.gut = organism.survival.config().max_gut;
        let left = organism.world.food()[0].amount;
        assert_eq!(organism.try_feed(0.1), 0.0);
        assert_eq!(organism.world.food()[0].amount, left);
    }

    #[test]
    fn feeding_raises_reward_and_records_the_source_memory() {
        let mut organism = build_organism(&OrganismConfig::new(100)).unwrap();
        let source = organism.world.food()[0];
        organism.body.x = source.position[0];
        organism.body.y = source.position[1];

        let trace_before = organism.network.reward_trace();
        let eaten = organism.try_feed(0.1);
        assert!(eaten > 0.0);
        assert!(organism.network.reward_trace() > trace_before);
        assert!(organism.last_reward > 0.0);

        let remembered = organism
            .memory
            .position()
            .expect("food should be remembered");
        assert!((remembered[0] - source.position[0]).abs() < 1e-6);
        assert!((remembered[1] - source.position[1]).abs() < 1e-6);
        assert!(organism.memory.strength() > 0.0);
    }

    #[test]
    fn disabled_reward_reports_no_applied_reward() {
        let mut config = OrganismConfig::new(100);
        config.reward.enabled = false;
        let mut organism = build_organism(&config).unwrap();
        let source = organism.world.food()[0];
        organism.body.x = source.position[0];
        organism.body.y = source.position[1];

        let eaten = organism.try_feed(0.1);
        assert!(eaten > 0.0);
        assert_eq!(organism.network.reward_trace(), 0.0);
        assert_eq!(organism.last_reward, 0.0);
    }

    #[test]
    fn resting_raises_reward() {
        let mut config = OrganismConfig::new(100);
        config.world.food.clear();
        let mut organism = build_organism(&config).unwrap();
        // Put the fly below the rest-exit threshold so the step stays in the
        // rest state. There is no food to confound the reward trace.
        organism.survival.energy = organism.survival.config().rest_enter_energy + 0.01;
        organism.survival.resting = true;

        let trace_before = organism.network.reward_trace();
        let mut rng = Rng::new(3);
        organism.step(&mut rng).unwrap();

        assert!(organism.survival.resting);
        assert!(organism.network.reward_trace() > trace_before);
        assert!(organism.last_reward > 0.0);
    }

    #[test]
    fn remembered_food_biases_visual_input_and_turning() {
        let steering = |memory_at: [f64; 2]| {
            let mut config = OrganismConfig::new(1_000);
            config.plasticity = false;
            config.memory.enabled = true;
            config.world = WorldConfig::empty();
            let mut organism = build_organism(&config).unwrap();
            for _ in 0..20 {
                organism.memory.remember(memory_at);
            }
            organism.apply_memory_recall().unwrap();

            let left = organism
                .network
                .external_current(organism.receptors.vision_left_range.start)
                .unwrap();
            let right = organism
                .network
                .external_current(organism.receptors.vision_right_range.start)
                .unwrap();

            let mut rng = Rng::new(7);
            let mut turn = 0.0f64;
            for _ in 0..400 {
                organism.step(&mut rng).unwrap();
                turn += f64::from(organism.last_drive.turn_hz);
            }
            (left - right, turn)
        };

        let (left_bias, left_turn) = steering([0.0, 300.0]);
        let (right_bias, right_turn) = steering([0.0, -300.0]);
        assert!(left_bias > 0.0, "left memory should excite the left eye");
        assert!(right_bias < 0.0, "right memory should excite the right eye");
        assert!(
            left_turn > 0.0,
            "left memory should produce a left turn, got {left_turn}"
        );
        assert!(
            right_turn < 0.0,
            "right memory should produce a right turn, got {right_turn}"
        );
    }

    #[test]
    fn reward_training_strengthens_the_odour_to_forward_pathway() {
        let mean_pathway_weight = |rewarded: bool| {
            let mut config = OrganismConfig::new(1_000);
            config.plasticity = true;
            config.memory.enabled = false;
            config.reward.ltp_gain = 8.0;
            config.reward.ltd_gain = 0.0;
            // Empty world so only the injected pairing drives the pools.
            config.world = WorldConfig::empty();
            let mut organism = build_organism(&config).unwrap();
            let odour = organism.receptors.odour_range.clone();
            let forward = organism.motors.forward_range.clone();
            let mut rng = Rng::new(5);

            if rewarded {
                organism.network.apply_reward(1.0);
            }
            // Paired trials: odour first, then the forward motor pool. Only the
            // reward trace differs between the two runs.
            for _ in 0..6 {
                for _ in 0..20 {
                    for neuron in odour.clone() {
                        organism
                            .network
                            .add_external_current(neuron, 300.0)
                            .unwrap();
                    }
                    organism.step(&mut rng).unwrap();
                }
                for _ in 0..20 {
                    for neuron in forward.clone() {
                        organism
                            .network
                            .add_external_current(neuron, 300.0)
                            .unwrap();
                    }
                    organism.step(&mut rng).unwrap();
                }
                if rewarded {
                    organism.network.apply_reward(1.0);
                }
            }

            let mut sum = 0.0f64;
            let mut count = 0usize;
            for synapse in organism.network.synapses() {
                if odour.contains(&(synapse.pre as usize))
                    && forward.contains(&(synapse.post as usize))
                {
                    sum += f64::from(synapse.weight);
                    count += 1;
                }
            }
            assert!(count > 0, "the odour -> forward pathway should exist");
            (
                sum / count as f64,
                organism.network.learning_stats().rewarded_updates,
            )
        };

        let (control, control_rewarded) = mean_pathway_weight(false);
        let (rewarded, rewarded_updates) = mean_pathway_weight(true);
        assert_eq!(control_rewarded, 0);
        assert!(rewarded_updates > 0);
        assert!(
            rewarded > control + 0.5,
            "reward pairing should strengthen odour -> forward more: control {control:.3}, rewarded {rewarded:.3}"
        );
    }

    #[test]
    fn collision_keeps_the_body_inside_the_world() {
        let mut config = OrganismConfig::new(100);
        config.world = WorldConfig::empty();
        config.world.bounds = Bounds::new(-50.0, 50.0, -50.0, 50.0);
        config.world.body_radius = 2.0;
        let mut organism = build_organism(&config).unwrap();
        organism.body.x = 100.0;
        organism.body.y = 100.0;

        let mut rng = Rng::new(13);
        for _ in 0..50 {
            for neuron in organism.motors.forward_range.clone() {
                organism.network.add_external_current(neuron, 80.0).unwrap();
            }
            organism.step(&mut rng).unwrap();
        }
        assert!(organism.body.x <= 48.0 + 1e-9);
        assert!(organism.body.y <= 48.0 + 1e-9);
        assert!(organism.last_collision);
    }

    #[test]
    fn world_food_depletes_and_regrows_during_organism_use() {
        let mut config = OrganismConfig::new(100);
        config.world = WorldConfig::empty();
        config.world.food = vec![FoodSource::new([0.0, 0.0], 1.0, 2.0, 10.0, 1.0, 0.5, 1.0)];
        let mut organism = build_organism(&config).unwrap();
        let eaten = organism.try_feed(0.5);
        assert!(eaten > 0.0);
        let after_eating = organism.world.food()[0].amount;
        assert!(after_eating < 1.0);

        organism.world.step(1.0);
        assert!(organism.world.food()[0].amount > after_eating);
    }

    #[test]
    fn activity_and_rest_modulate_the_input_side_only() {
        let mut organism = build_organism(&OrganismConfig::new(100)).unwrap();
        assert!(body_activity(&organism.body) < 0.01);

        organism.survival.hunger = 1.0;
        organism.survival.energy = 0.0;
        let tired_gain = organism.survival.modulation();
        organism.survival.energy = 1.0;
        organism.survival.resting = true;
        let resting_gain = organism.survival.modulation();
        assert!(tired_gain.vision_gain < resting_gain.vision_gain);
        assert!(resting_gain.background_gain < tired_gain.background_gain);

        // Survival state never writes to the motor readout or body drive.
        let rates = organism.last_rates;
        let drive = organism.last_drive;
        organism.survival.update(1.0, 1.0);
        assert_eq!(organism.last_rates, rates);
        assert_eq!(organism.last_drive, drive);
    }

    #[test]
    fn body_activity_tracks_speed_and_turn_rate() {
        let mut body = Body::new(BodyConfig::default());
        body.speed = body.config.max_speed * 0.5;
        let slow = body_activity(&body);
        body.speed = body.config.max_speed;
        body.turn_rate = body.config.max_turn_rate;
        let fast = body_activity(&body);
        assert!(fast > slow);
        assert!(fast <= 1.0);
    }
}

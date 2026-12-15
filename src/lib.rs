//! # Desktop Fly
//!
//! A biologically inspired digital organism. This crate is being built in
//! phases. Phases 1–2 provide the neural substrate; phase 3 adds the body,
//! receptors, and closed sensorimotor loop; phase 4 adds slow survival
//! physiology; phase 5 adds reward-modulated plasticity and food memory;
//! phase 6 adds a navigable 2D world; **phase 7 adds versioned persistence**:
//!
//! * leaky integrate-and-fire (LIF) neurons,
//! * sparse, delay-aware synapses,
//! * a structure-of-arrays (SoA) spiking network,
//! * spike-timing-dependent plasticity (STDP),
//! * reward-modulated excitatory STDP driven by food and rest,
//! * a scalable receptor/local/inhibitory/motor circuit,
//! * vision, odour, and touch receptor encoders,
//! * filtered motor readout and 2D body physics,
//! * hunger, energy, feeding, rest, and metabolism as input-side modulation,
//! * a remembered food location that biases visual receptor input,
//! * a bounded world with distributed food, regrowth, obstacles, surfaces,
//!   lights, occlusion, touch, and collision,
//! * versioned, checksummed, atomic saves of the whole organism.
//!
//! The neural engine, body, survival layer, memory, world, and save format have
//! no dependency on rendering, Windows, or any other platform code. The desktop
//! overlay lives only in the separate `fly-desktop` binary.
//!
//! ## Scientific honesty
//!
//! This is a biologically *inspired* simulation, not a complete fly, not a
//! claim of insect cognition, and not proof of consciousness. The neuron model
//! is deliberately reduced. See `docs/ARCHITECTURE.md` for the equations,
//! units, simplifications, and known limitations.
//!
//! ## Quick start
//!
//! ```text
//! cargo run --release
//! cargo run --release --bin fly-organism -- --duration 20
//! cargo run --release --bin fly-conditioning
//! cargo run --release --bin fly-desktop -- --smoke-test
//! cargo test
//! cargo run --release --bin brain-bench -- --steps 500
//! ```

#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod body;
pub mod brain;
pub mod circuit;
pub mod memory;
pub mod monitoring;
pub mod organism;
pub mod rng;
pub mod save;
pub mod senses;
pub mod survival;
pub mod world;

pub use body::{wrap_angle, Body, BodyConfig, MotorDrive, MotorRates};
pub use brain::learning::{LearningConfig, LearningStats, RewardConfig};
pub use brain::network::{
    GroupId, Network, NetworkError, NetworkSnapshot, RandomProjection, StepReport,
};
pub use brain::neuron::{NeuronKind, NeuronParams};
pub use brain::plasticity::StdpParams;
pub use brain::synapse::{Synapse, SynapseKind};
pub use circuit::{
    build_circuit, Circuit, CircuitConfig, CircuitGroups, DriveConfig, ProjectionReport,
};
pub use memory::{MemoryRecall, SpatialMemoryConfig, SpatialMemorySnapshot, SpatialMemoryState};
pub use monitoring::{
    connectivity_summary, group_snapshots, weight_summary, ActivityTrace, ConnectivitySummary,
    GroupSnapshot, WeightSummary,
};
pub use organism::{
    build_organism, decode_motor, MotorConfig, MotorGroups, MotorReadout, Organism, OrganismConfig,
    OrganismDriveConfig, ReceptorGroups,
};
pub use rng::Rng;
pub use save::{load_from_bytes, load_organism, save_organism, save_to_bytes, SaveError};
pub use senses::{receptor_currents, ReceptorCurrents, SenseConfig, SensorFrame};
pub use survival::{SurvivalConfig, SurvivalModulation, SurvivalState};
pub use world::{
    Bounds, FoodSource, LightSource, Meal, Obstacle, Surface, World, WorldConfig, WorldSnapshot,
};

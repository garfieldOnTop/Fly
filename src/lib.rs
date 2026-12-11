//! # Desktop Fly
//!
//! A biologically inspired digital organism. This crate is being built in
//! phases; **phase 1 is the neural substrate**:
//!
//! * leaky integrate-and-fire (LIF) neurons,
//! * sparse, delay-aware synapses,
//! * a structure-of-arrays (SoA) spiking network,
//! * spike-timing-dependent plasticity (STDP),
//! * a deterministic simulation loop and inspection tools.
//!
//! The neural engine has no dependency on rendering, Windows, or any other
//! platform code. Higher layers (body, environment, desktop shell) are added in
//! later phases and are intentionally absent here.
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
//! cargo test
//! cargo run --release --bin brain-bench -- --steps 500
//! ```

#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]

pub mod brain;
pub mod circuit;
pub mod monitoring;
pub mod rng;

pub use brain::learning::{LearningConfig, LearningStats};
pub use brain::network::{GroupId, Network, NetworkError, RandomProjection, StepReport};
pub use brain::neuron::{NeuronKind, NeuronParams};
pub use brain::plasticity::StdpParams;
pub use brain::synapse::{Synapse, SynapseKind};
pub use circuit::{
    build_circuit, Circuit, CircuitConfig, CircuitGroups, DriveConfig, ProjectionReport,
};
pub use monitoring::{
    connectivity_summary, group_snapshots, weight_summary, ActivityTrace, ConnectivitySummary,
    GroupSnapshot, WeightSummary,
};
pub use rng::Rng;

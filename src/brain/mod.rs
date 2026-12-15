//! Spiking neural network substrate.
//!
//! The brain is split into focused modules:
//!
//! * [`neuron`] — LIF parameters and neuron types.
//! * [`synapse`] — directed, delayed, signed synapses.
//! * [`plasticity`] — the STDP learning rule.
//! * [`learning`] — learning configuration and counters.
//! * [`network`] — the SoA simulation engine and sparse wiring.
//!
//! Rendering, the fly's body, and Windows integration intentionally live
//! outside this module.

pub mod learning;
pub mod network;
pub mod neuron;
pub mod plasticity;
pub mod synapse;

pub use learning::{LearningConfig, LearningStats, RewardConfig};
pub use network::{GroupId, Network, NetworkError, NetworkSnapshot, RandomProjection, StepReport};
pub use neuron::{NeuronKind, NeuronParams};
pub use plasticity::StdpParams;
pub use synapse::{Synapse, SynapseKind};

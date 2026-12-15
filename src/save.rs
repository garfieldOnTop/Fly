//! Versioned, checksummed, corruption-resistant organism saves.
//!
//! Phase 7 persists the complete simulation: configuration, network state,
//! body, world, survival, memory, motor filter, recent outputs, and RNG state.
//! The format is deliberately simple and dependency-free:
//!
//! ```text
//! magic "DFLY" | version u16 | payload length u64 | FNV-1a checksum u32 | payload
//! ```
//!
//! The payload is a little-endian binary encoding of the configuration and
//! dynamic state. Unknown versions are rejected instead of guessed at.
//!
//! Writes are atomic in the practical Windows sense: the new file is written to
//! a sibling `.tmp`, the previous file is moved to `.bak`, and the temporary
//! file is renamed into place. [`load_organism`] falls back to `.bak` when the
//! main file is missing or corrupt. The backup is intentionally kept so a bad
//! save cannot erase the last good one.
//!
//! This module never touches the desktop or Windows APIs. It is ordinary
//! library code and therefore stays inside the crate's `forbid(unsafe_code)`
//! boundary.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::body::{BodyConfig, MotorDrive, MotorRates};
use crate::brain::learning::{LearningConfig, LearningStats, RewardConfig};
use crate::brain::network::{NetworkSnapshot, NeuronGroup};
use crate::brain::neuron::{NeuronKind, NeuronParams};
use crate::brain::plasticity::StdpParams;
use crate::brain::synapse::{Synapse, SynapseKind};
use crate::memory::{MemoryRecall, SpatialMemoryConfig, SpatialMemorySnapshot};
use crate::organism::{build_organism, MotorConfig, Organism, OrganismConfig, OrganismDriveConfig};
use crate::rng::Rng;
use crate::senses::{ReceptorCurrents, SenseConfig, SensorFrame};
use crate::survival::{SurvivalConfig, SurvivalModulation};
use crate::world::{
    Bounds, FoodSource, LightSource, Obstacle, Surface, WorldConfig, WorldSnapshot,
};

/// File magic. Changing it is a breaking format change.
const MAGIC: &[u8; 4] = b"DFLY";
/// Current payload version.
const VERSION: u16 = 1;
/// Largest payload accepted by the loader, as a basic allocation guard.
const MAX_PAYLOAD_BYTES: usize = 512 * 1024 * 1024;
/// Largest string accepted by the loader.
const MAX_STRING_BYTES: usize = 1024 * 1024;
/// Largest element count accepted for a serialized vector.
const MAX_VECTOR_ITEMS: u64 = 16_000_000;

/// Errors produced while saving or loading an organism.
#[derive(Debug)]
pub enum SaveError {
    /// A filesystem operation failed.
    Io(io::Error),
    /// The file does not start with the expected magic.
    InvalidMagic,
    /// The file uses an unsupported format version.
    UnsupportedVersion(u16),
    /// The payload checksum does not match.
    ChecksumMismatch { expected: u32, actual: u32 },
    /// The file ended before the expected data was read.
    Truncated { needed: usize, available: usize },
    /// A length or count was too large to be plausible.
    TooLarge,
    /// The payload is structurally valid but semantically invalid.
    InvalidData(&'static str),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "save I/O error: {error}"),
            Self::InvalidMagic => write!(f, "not a Desktop Fly save (bad magic)"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported save version {version}")
            }
            Self::ChecksumMismatch { expected, actual } => write!(
                f,
                "save checksum mismatch (expected {expected:08x}, got {actual:08x})"
            ),
            Self::Truncated { needed, available } => {
                write!(
                    f,
                    "save is truncated: needed {needed} bytes, {available} available"
                )
            }
            Self::TooLarge => write!(f, "save contains an implausibly large length"),
            Self::InvalidData(reason) => write!(f, "invalid save data: {reason}"),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Encode an organism and its RNG into a complete save file.
pub fn save_to_bytes(organism: &Organism, rng: &Rng) -> Vec<u8> {
    let payload = encode_payload(organism, rng);
    let mut out = Vec::with_capacity(18 + payload.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(&fnv1a(&payload).to_le_bytes());
    out.extend_from_slice(&payload);
    out
}

/// Decode a complete save file into an organism and RNG.
pub fn load_from_bytes(bytes: &[u8]) -> Result<(Organism, Rng), SaveError> {
    let mut reader = Reader::new(bytes);
    if reader.take(MAGIC.len())? != MAGIC {
        return Err(SaveError::InvalidMagic);
    }
    let version = reader.u16()?;
    if version != VERSION {
        return Err(SaveError::UnsupportedVersion(version));
    }
    let payload_len = reader.u64()?;
    let payload_len = usize::try_from(payload_len).map_err(|_| SaveError::TooLarge)?;
    if payload_len > MAX_PAYLOAD_BYTES {
        return Err(SaveError::TooLarge);
    }
    let expected = reader.u32()?;
    if reader.remaining() != payload_len {
        return Err(SaveError::InvalidData(
            "save payload length does not match file size",
        ));
    }
    let payload = reader.take(payload_len)?;
    let actual = fnv1a(payload);
    if actual != expected {
        return Err(SaveError::ChecksumMismatch { expected, actual });
    }
    decode_payload(payload)
}

/// Write an organism save atomically.
///
/// The parent directory is created if needed. The previous save is retained as
/// `<path>.bak` so [`load_organism`] can recover from a corrupt main file.
pub fn save_organism(
    path: impl AsRef<Path>,
    organism: &Organism,
    rng: &Rng,
) -> Result<(), SaveError> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let bytes = save_to_bytes(organism, rng);
    let temp = sibling(path, ".tmp");
    let backup = sibling(path, ".bak");

    {
        use std::io::Write;
        let mut file = fs::File::create(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }

    if path.exists() {
        if backup.exists() {
            fs::remove_file(&backup)?;
        }
        fs::rename(path, &backup)?;
    }

    match fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            // Put the previous save back so a failed write does not destroy it.
            if backup.exists() && !path.exists() {
                let _ = fs::rename(&backup, path);
            }
            let _ = fs::remove_file(&temp);
            Err(SaveError::Io(error))
        }
    }
}

/// Load an organism save, falling back to `<path>.bak` when necessary.
///
/// The backup is tried when the main file is missing, truncated, corrupt, or
/// from an unsupported version. If both fail, the main file's error is
/// returned.
pub fn load_organism(path: impl AsRef<Path>) -> Result<(Organism, Rng), SaveError> {
    let path = path.as_ref();
    let primary = load_path(path);
    match primary {
        Ok(value) => Ok(value),
        Err(primary_error) => {
            let backup = sibling(path, ".bak");
            if backup.exists() {
                match load_path(&backup) {
                    Ok(value) => Ok(value),
                    Err(_) => Err(primary_error),
                }
            } else {
                Err(primary_error)
            }
        }
    }
}

fn load_path(path: &Path) -> Result<(Organism, Rng), SaveError> {
    let bytes = fs::read(path)?;
    load_from_bytes(&bytes)
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn fnv1a(bytes: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for &byte in bytes {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

// -------------------------------------------------------------------------
// Encoding
// -------------------------------------------------------------------------

fn encode_payload(organism: &Organism, rng: &Rng) -> Vec<u8> {
    let mut writer = Writer::new();
    organism.config.save(&mut writer);
    organism.network.snapshot().save(&mut writer);

    organism.body.x.save(&mut writer);
    organism.body.y.save(&mut writer);
    organism.body.heading.save(&mut writer);
    organism.body.speed.save(&mut writer);
    organism.body.turn_rate.save(&mut writer);
    organism.body.distance_travelled.save(&mut writer);

    organism.world.snapshot().save(&mut writer);

    organism.survival.hunger.save(&mut writer);
    organism.survival.energy.save(&mut writer);
    organism.survival.gut.save(&mut writer);
    organism.survival.resting.save(&mut writer);
    organism.survival.food_eaten.save(&mut writer);
    organism.survival.rest_time_s.save(&mut writer);

    organism.memory.snapshot().save(&mut writer);
    organism.readout.raw_rates().save(&mut writer);
    rng.state().save(&mut writer);
    organism.background_draws().save(&mut writer);

    organism.last_frame.save(&mut writer);
    organism.last_rates.save(&mut writer);
    organism.last_drive.save(&mut writer);
    organism.last_currents.save(&mut writer);
    organism.last_collision.save(&mut writer);
    organism.last_modulation.save(&mut writer);
    organism.last_memory_recall.save(&mut writer);
    organism.last_food_consumed.save(&mut writer);
    organism.last_reward.save(&mut writer);

    writer.into_bytes()
}

fn decode_payload(payload: &[u8]) -> Result<(Organism, Rng), SaveError> {
    let mut reader = Reader::new(payload);
    let config = OrganismConfig::load(&mut reader)?;
    config
        .validate()
        .map_err(|_| SaveError::InvalidData("saved organism configuration is invalid"))?;
    let network = NetworkSnapshot::load(&mut reader)?;

    let x: f64 = Save::load(&mut reader)?;
    let y: f64 = Save::load(&mut reader)?;
    let heading: f32 = Save::load(&mut reader)?;
    let speed: f32 = Save::load(&mut reader)?;
    let turn_rate: f32 = Save::load(&mut reader)?;
    let distance_travelled: f64 = Save::load(&mut reader)?;
    let world = WorldSnapshot::load(&mut reader)?;

    let hunger: f32 = Save::load(&mut reader)?;
    let energy: f32 = Save::load(&mut reader)?;
    let gut: f32 = Save::load(&mut reader)?;
    let resting: bool = Save::load(&mut reader)?;
    let food_eaten: f32 = Save::load(&mut reader)?;
    let rest_time_s: f64 = Save::load(&mut reader)?;

    let memory = SpatialMemorySnapshot::load(&mut reader)?;
    let rates: [f32; 3] = Save::load(&mut reader)?;
    let rng_state: u64 = Save::load(&mut reader)?;
    let background_draws: usize = Save::load(&mut reader)?;

    let last_frame = SensorFrame::load(&mut reader)?;
    let last_rates = MotorRates::load(&mut reader)?;
    let last_drive = MotorDrive::load(&mut reader)?;
    let last_currents = ReceptorCurrents::load(&mut reader)?;
    let last_collision: bool = Save::load(&mut reader)?;
    let last_modulation = SurvivalModulation::load(&mut reader)?;
    let last_memory_recall = MemoryRecall::load(&mut reader)?;
    let last_food_consumed: f32 = Save::load(&mut reader)?;
    let last_reward: f32 = Save::load(&mut reader)?;

    if !reader.is_empty() {
        return Err(SaveError::InvalidData("save payload has trailing bytes"));
    }

    let mut organism = build_organism(&config)
        .map_err(|_| SaveError::InvalidData("saved organism configuration cannot be rebuilt"))?;
    organism
        .network
        .restore(&network)
        .map_err(SaveError::InvalidData)?;

    if !x.is_finite()
        || !y.is_finite()
        || !heading.is_finite()
        || !speed.is_finite()
        || !turn_rate.is_finite()
        || !distance_travelled.is_finite()
        || speed < 0.0
        || distance_travelled < 0.0
    {
        return Err(SaveError::InvalidData("saved body state is invalid"));
    }
    organism.body.x = x;
    organism.body.y = y;
    organism.body.heading = heading;
    organism.body.speed = speed;
    organism.body.turn_rate = turn_rate;
    organism.body.distance_travelled = distance_travelled;

    organism
        .world
        .restore(&world)
        .map_err(SaveError::InvalidData)?;

    let max_gut = organism.survival.config().max_gut;
    if !hunger.is_finite()
        || !(0.0..=1.0).contains(&hunger)
        || !energy.is_finite()
        || !(0.0..=1.0).contains(&energy)
        || !gut.is_finite()
        || gut < 0.0
        || gut > max_gut + 1e-6
        || !food_eaten.is_finite()
        || food_eaten < 0.0
        || !rest_time_s.is_finite()
        || rest_time_s < 0.0
    {
        return Err(SaveError::InvalidData("saved survival state is invalid"));
    }
    organism.survival.hunger = hunger;
    organism.survival.energy = energy;
    organism.survival.gut = gut;
    organism.survival.resting = resting;
    organism.survival.food_eaten = food_eaten;
    organism.survival.rest_time_s = rest_time_s;

    organism
        .memory
        .restore(&memory)
        .map_err(SaveError::InvalidData)?;
    organism
        .readout
        .restore_rates(rates)
        .map_err(SaveError::InvalidData)?;
    organism
        .restore_background_draws(background_draws)
        .map_err(SaveError::InvalidData)?;

    let rng =
        Rng::from_state(rng_state).ok_or(SaveError::InvalidData("saved RNG state is invalid"))?;

    if !last_food_consumed.is_finite()
        || last_food_consumed < 0.0
        || !last_reward.is_finite()
        || last_reward < 0.0
    {
        return Err(SaveError::InvalidData("saved recent outputs are invalid"));
    }
    organism.last_frame = last_frame.clamped();
    organism.last_rates = last_rates;
    organism.last_drive = last_drive;
    organism.last_currents = last_currents;
    organism.last_collision = last_collision;
    organism.last_modulation = last_modulation;
    organism.last_memory_recall = last_memory_recall;
    organism.last_food_consumed = last_food_consumed;
    organism.last_reward = last_reward;

    Ok((organism, rng))
}

// -------------------------------------------------------------------------
// Binary reader/writer
// -------------------------------------------------------------------------

struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn u16(&mut self, value: u16) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    fn f32(&mut self, value: f32) {
        self.u32(value.to_bits());
    }

    fn f64(&mut self, value: f64) {
        self.u64(value.to_bits());
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.position
    }

    fn is_empty(&self) -> bool {
        self.position >= self.bytes.len()
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], SaveError> {
        let end = self
            .position
            .checked_add(length)
            .ok_or(SaveError::TooLarge)?;
        if end > self.bytes.len() {
            return Err(SaveError::Truncated {
                needed: length,
                available: self.remaining(),
            });
        }
        let slice = &self.bytes[self.position..end];
        self.position = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, SaveError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, SaveError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, SaveError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, SaveError> {
        let bytes = self.take(8)?;
        Ok(u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn f32(&mut self) -> Result<f32, SaveError> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn f64(&mut self) -> Result<f64, SaveError> {
        Ok(f64::from_bits(self.u64()?))
    }
}

// -------------------------------------------------------------------------
// Save trait
// -------------------------------------------------------------------------

trait Save: Sized {
    fn save(&self, writer: &mut Writer);
    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError>;
}

impl Save for u8 {
    fn save(&self, writer: &mut Writer) {
        writer.u8(*self);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        reader.u8()
    }
}

impl Save for bool {
    fn save(&self, writer: &mut Writer) {
        writer.u8(u8::from(*self));
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        match reader.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(SaveError::InvalidData("invalid boolean")),
        }
    }
}

impl Save for u16 {
    fn save(&self, writer: &mut Writer) {
        writer.u16(*self);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        reader.u16()
    }
}

impl Save for u32 {
    fn save(&self, writer: &mut Writer) {
        writer.u32(*self);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        reader.u32()
    }
}

impl Save for u64 {
    fn save(&self, writer: &mut Writer) {
        writer.u64(*self);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        reader.u64()
    }
}

impl Save for usize {
    fn save(&self, writer: &mut Writer) {
        writer.u64(*self as u64);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        usize::try_from(reader.u64()?).map_err(|_| SaveError::TooLarge)
    }
}

impl Save for f32 {
    fn save(&self, writer: &mut Writer) {
        writer.f32(*self);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        reader.f32()
    }
}

impl Save for f64 {
    fn save(&self, writer: &mut Writer) {
        writer.f64(*self);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        reader.f64()
    }
}

impl Save for String {
    fn save(&self, writer: &mut Writer) {
        writer.u64(self.len() as u64);
        writer.raw(self.as_bytes());
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        let length = reader.u64()?;
        let length = usize::try_from(length).map_err(|_| SaveError::TooLarge)?;
        if length > MAX_STRING_BYTES {
            return Err(SaveError::TooLarge);
        }
        let bytes = reader.take(length)?;
        std::str::from_utf8(bytes)
            .map(|text| text.to_owned())
            .map_err(|_| SaveError::InvalidData("invalid UTF-8 string"))
    }
}

impl<T: Save> Save for Vec<T> {
    fn save(&self, writer: &mut Writer) {
        writer.u64(self.len() as u64);
        for item in self {
            item.save(writer);
        }
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        let count = reader.u64()?;
        if count > MAX_VECTOR_ITEMS {
            return Err(SaveError::TooLarge);
        }
        let mut items = Vec::with_capacity((count as usize).min(4096));
        for _ in 0..count {
            items.push(T::load(reader)?);
        }
        Ok(items)
    }
}

impl<T: Save, const N: usize> Save for [T; N] {
    fn save(&self, writer: &mut Writer) {
        for item in self {
            item.save(writer);
        }
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        let mut items = Vec::with_capacity(N);
        for _ in 0..N {
            items.push(T::load(reader)?);
        }
        items
            .try_into()
            .map_err(|_| SaveError::InvalidData("fixed array length mismatch"))
    }
}

// -------------------------------------------------------------------------
// Domain types
// -------------------------------------------------------------------------

impl Save for NeuronKind {
    fn save(&self, writer: &mut Writer) {
        writer.u8(match self {
            Self::Excitatory => 0,
            Self::Inhibitory => 1,
        });
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        match reader.u8()? {
            0 => Ok(Self::Excitatory),
            1 => Ok(Self::Inhibitory),
            _ => Err(SaveError::InvalidData("invalid neuron kind")),
        }
    }
}

impl Save for SynapseKind {
    fn save(&self, writer: &mut Writer) {
        writer.u8(match self {
            Self::Excitatory => 0,
            Self::Inhibitory => 1,
        });
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        match reader.u8()? {
            0 => Ok(Self::Excitatory),
            1 => Ok(Self::Inhibitory),
            _ => Err(SaveError::InvalidData("invalid synapse kind")),
        }
    }
}

impl Save for NeuronParams {
    fn save(&self, writer: &mut Writer) {
        self.v_rest.save(writer);
        self.v_reset.save(writer);
        self.v_threshold.save(writer);
        self.tau_m.save(writer);
        self.tau_syn.save(writer);
        self.refractory_ms.save(writer);
        self.v_min.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            v_rest: Save::load(reader)?,
            v_reset: Save::load(reader)?,
            v_threshold: Save::load(reader)?,
            tau_m: Save::load(reader)?,
            tau_syn: Save::load(reader)?,
            refractory_ms: Save::load(reader)?,
            v_min: Save::load(reader)?,
        })
    }
}

impl Save for NeuronGroup {
    fn save(&self, writer: &mut Writer) {
        self.name.save(writer);
        self.kind.save(writer);
        self.start.save(writer);
        self.end.save(writer);
        self.params.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            name: Save::load(reader)?,
            kind: Save::load(reader)?,
            start: Save::load(reader)?,
            end: Save::load(reader)?,
            params: Save::load(reader)?,
        })
    }
}

impl Save for Synapse {
    fn save(&self, writer: &mut Writer) {
        self.pre.save(writer);
        self.post.save(writer);
        self.weight.save(writer);
        self.kind.save(writer);
        self.delay_steps.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            pre: Save::load(reader)?,
            post: Save::load(reader)?,
            weight: Save::load(reader)?,
            kind: Save::load(reader)?,
            delay_steps: Save::load(reader)?,
        })
    }
}

impl Save for StdpParams {
    fn save(&self, writer: &mut Writer) {
        self.a_plus.save(writer);
        self.a_minus.save(writer);
        self.tau_plus_ms.save(writer);
        self.tau_minus_ms.save(writer);
        self.w_max_excitatory.save(writer);
        self.w_max_inhibitory.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            a_plus: Save::load(reader)?,
            a_minus: Save::load(reader)?,
            tau_plus_ms: Save::load(reader)?,
            tau_minus_ms: Save::load(reader)?,
            w_max_excitatory: Save::load(reader)?,
            w_max_inhibitory: Save::load(reader)?,
        })
    }
}

impl Save for RewardConfig {
    fn save(&self, writer: &mut Writer) {
        self.enabled.save(writer);
        self.tau_ms.save(writer);
        self.max_trace.save(writer);
        self.ltp_gain.save(writer);
        self.ltd_gain.save(writer);
        self.food_reward_per_unit.save(writer);
        self.rest_reward_per_s.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            enabled: Save::load(reader)?,
            tau_ms: Save::load(reader)?,
            max_trace: Save::load(reader)?,
            ltp_gain: Save::load(reader)?,
            ltd_gain: Save::load(reader)?,
            food_reward_per_unit: Save::load(reader)?,
            rest_reward_per_s: Save::load(reader)?,
        })
    }
}

impl Save for LearningConfig {
    fn save(&self, writer: &mut Writer) {
        self.enabled.save(writer);
        self.stdp.save(writer);
        self.reward.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            enabled: Save::load(reader)?,
            stdp: Save::load(reader)?,
            reward: Save::load(reader)?,
        })
    }
}

impl Save for LearningStats {
    fn save(&self, writer: &mut Writer) {
        self.potentiation_updates.save(writer);
        self.depression_updates.save(writer);
        self.clamped_updates.save(writer);
        self.rewarded_updates.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            potentiation_updates: Save::load(reader)?,
            depression_updates: Save::load(reader)?,
            clamped_updates: Save::load(reader)?,
            rewarded_updates: Save::load(reader)?,
        })
    }
}

impl Save for BodyConfig {
    fn save(&self, writer: &mut Writer) {
        self.thrust_gain.save(writer);
        self.linear_drag.save(writer);
        self.turn_gain.save(writer);
        self.turn_drag.save(writer);
        self.max_speed.save(writer);
        self.max_turn_rate.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            thrust_gain: Save::load(reader)?,
            linear_drag: Save::load(reader)?,
            turn_gain: Save::load(reader)?,
            turn_drag: Save::load(reader)?,
            max_speed: Save::load(reader)?,
            max_turn_rate: Save::load(reader)?,
        })
    }
}

impl Save for SenseConfig {
    fn save(&self, writer: &mut Writer) {
        self.tonic_mv.save(writer);
        self.vision_gain_mv.save(writer);
        self.odour_gain_mv.save(writer);
        self.touch_gain_mv.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            tonic_mv: Save::load(reader)?,
            vision_gain_mv: Save::load(reader)?,
            odour_gain_mv: Save::load(reader)?,
            touch_gain_mv: Save::load(reader)?,
        })
    }
}

impl Save for MotorConfig {
    fn save(&self, writer: &mut Writer) {
        self.filter_tau_ms.save(writer);
        self.forward_threshold_hz.save(writer);
        self.turn_threshold_hz.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            filter_tau_ms: Save::load(reader)?,
            forward_threshold_hz: Save::load(reader)?,
            turn_threshold_hz: Save::load(reader)?,
        })
    }
}

impl Save for OrganismDriveConfig {
    fn save(&self, writer: &mut Writer) {
        self.local_tonic_mv.save(writer);
        self.inhibitory_tonic_mv.save(writer);
        self.motor_tonic_mv.save(writer);
        self.background_kick_mv.save(writer);
        self.background_hz.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            local_tonic_mv: Save::load(reader)?,
            inhibitory_tonic_mv: Save::load(reader)?,
            motor_tonic_mv: Save::load(reader)?,
            background_kick_mv: Save::load(reader)?,
            background_hz: Save::load(reader)?,
        })
    }
}

impl Save for SurvivalConfig {
    fn save(&self, writer: &mut Writer) {
        self.hunger_rate_per_s.save(writer);
        self.activity_hunger_rate_per_s.save(writer);
        self.energy_drain_per_s.save(writer);
        self.activity_energy_drain_per_s.save(writer);
        self.rest_recovery_per_s.save(writer);
        self.rest_enter_energy.save(writer);
        self.rest_exit_energy.save(writer);
        self.metabolism_per_s.save(writer);
        self.energy_per_food_unit.save(writer);
        self.hunger_relief_per_food_unit.save(writer);
        self.max_gut.save(writer);
        self.hunger_odour_gain.save(writer);
        self.low_energy_vision_gain.save(writer);
        self.energy_background_floor.save(writer);
        self.hunger_background_gain.save(writer);
        self.rest_background_gain.save(writer);
        self.initial_hunger.save(writer);
        self.initial_energy.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            hunger_rate_per_s: Save::load(reader)?,
            activity_hunger_rate_per_s: Save::load(reader)?,
            energy_drain_per_s: Save::load(reader)?,
            activity_energy_drain_per_s: Save::load(reader)?,
            rest_recovery_per_s: Save::load(reader)?,
            rest_enter_energy: Save::load(reader)?,
            rest_exit_energy: Save::load(reader)?,
            metabolism_per_s: Save::load(reader)?,
            energy_per_food_unit: Save::load(reader)?,
            hunger_relief_per_food_unit: Save::load(reader)?,
            max_gut: Save::load(reader)?,
            hunger_odour_gain: Save::load(reader)?,
            low_energy_vision_gain: Save::load(reader)?,
            energy_background_floor: Save::load(reader)?,
            hunger_background_gain: Save::load(reader)?,
            rest_background_gain: Save::load(reader)?,
            initial_hunger: Save::load(reader)?,
            initial_energy: Save::load(reader)?,
        })
    }
}

impl Save for SpatialMemoryConfig {
    fn save(&self, writer: &mut Writer) {
        self.enabled.save(writer);
        self.initial_strength.save(writer);
        self.learning_rate.save(writer);
        self.awake_decay_per_s.save(writer);
        self.sleep_consolidation_per_s.save(writer);
        self.max_strength.save(writer);
        self.recall_gain_mv.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            enabled: Save::load(reader)?,
            initial_strength: Save::load(reader)?,
            learning_rate: Save::load(reader)?,
            awake_decay_per_s: Save::load(reader)?,
            sleep_consolidation_per_s: Save::load(reader)?,
            max_strength: Save::load(reader)?,
            recall_gain_mv: Save::load(reader)?,
        })
    }
}

impl Save for Bounds {
    fn save(&self, writer: &mut Writer) {
        self.min_x.save(writer);
        self.max_x.save(writer);
        self.min_y.save(writer);
        self.max_y.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            min_x: Save::load(reader)?,
            max_x: Save::load(reader)?,
            min_y: Save::load(reader)?,
            max_y: Save::load(reader)?,
        })
    }
}

impl Save for LightSource {
    fn save(&self, writer: &mut Writer) {
        self.position.save(writer);
        self.intensity.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            position: Save::load(reader)?,
            intensity: Save::load(reader)?,
        })
    }
}

impl Save for FoodSource {
    fn save(&self, writer: &mut Writer) {
        self.position.save(writer);
        self.amount.save(writer);
        self.max_amount.save(writer);
        self.radius.save(writer);
        self.bite_rate.save(writer);
        self.regrowth_per_s.save(writer);
        self.odour_intensity.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            position: Save::load(reader)?,
            amount: Save::load(reader)?,
            max_amount: Save::load(reader)?,
            radius: Save::load(reader)?,
            bite_rate: Save::load(reader)?,
            regrowth_per_s: Save::load(reader)?,
            odour_intensity: Save::load(reader)?,
        })
    }
}

impl Save for Obstacle {
    fn save(&self, writer: &mut Writer) {
        match self {
            Self::Circle { centre, radius } => {
                writer.u8(0);
                centre.save(writer);
                radius.save(writer);
            }
            Self::Rect {
                centre,
                half_extents,
            } => {
                writer.u8(1);
                centre.save(writer);
                half_extents.save(writer);
            }
        }
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        match reader.u8()? {
            0 => Ok(Self::Circle {
                centre: Save::load(reader)?,
                radius: Save::load(reader)?,
            }),
            1 => Ok(Self::Rect {
                centre: Save::load(reader)?,
                half_extents: Save::load(reader)?,
            }),
            _ => Err(SaveError::InvalidData("invalid obstacle kind")),
        }
    }
}

impl Save for Surface {
    fn save(&self, writer: &mut Writer) {
        self.a.save(writer);
        self.b.save(writer);
        self.touch_range.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            a: Save::load(reader)?,
            b: Save::load(reader)?,
            touch_range: Save::load(reader)?,
        })
    }
}

impl Save for WorldConfig {
    fn save(&self, writer: &mut Writer) {
        self.bounds.save(writer);
        self.lights.save(writer);
        self.food.save(writer);
        self.obstacles.save(writer);
        self.surfaces.save(writer);
        self.light_scale.save(writer);
        self.odour_scale.save(writer);
        self.touch_range.save(writer);
        self.body_radius.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            bounds: Save::load(reader)?,
            lights: Save::load(reader)?,
            food: Save::load(reader)?,
            obstacles: Save::load(reader)?,
            surfaces: Save::load(reader)?,
            light_scale: Save::load(reader)?,
            odour_scale: Save::load(reader)?,
            touch_range: Save::load(reader)?,
            body_radius: Save::load(reader)?,
        })
    }
}

impl Save for WorldSnapshot {
    fn save(&self, writer: &mut Writer) {
        self.time_s.save(writer);
        self.food_amounts.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            time_s: Save::load(reader)?,
            food_amounts: Save::load(reader)?,
        })
    }
}

impl Save for SensorFrame {
    fn save(&self, writer: &mut Writer) {
        self.vision_left.save(writer);
        self.vision_right.save(writer);
        self.odour.save(writer);
        self.touch.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            vision_left: Save::load(reader)?,
            vision_right: Save::load(reader)?,
            odour: Save::load(reader)?,
            touch: Save::load(reader)?,
        })
    }
}

impl Save for MotorRates {
    fn save(&self, writer: &mut Writer) {
        self.forward_hz.save(writer);
        self.left_hz.save(writer);
        self.right_hz.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            forward_hz: Save::load(reader)?,
            left_hz: Save::load(reader)?,
            right_hz: Save::load(reader)?,
        })
    }
}

impl Save for MotorDrive {
    fn save(&self, writer: &mut Writer) {
        self.forward_hz.save(writer);
        self.turn_hz.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            forward_hz: Save::load(reader)?,
            turn_hz: Save::load(reader)?,
        })
    }
}

impl Save for ReceptorCurrents {
    fn save(&self, writer: &mut Writer) {
        self.vision_left_mv.save(writer);
        self.vision_right_mv.save(writer);
        self.odour_mv.save(writer);
        self.touch_mv.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            vision_left_mv: Save::load(reader)?,
            vision_right_mv: Save::load(reader)?,
            odour_mv: Save::load(reader)?,
            touch_mv: Save::load(reader)?,
        })
    }
}

impl Save for SurvivalModulation {
    fn save(&self, writer: &mut Writer) {
        self.vision_gain.save(writer);
        self.odour_gain.save(writer);
        self.touch_gain.save(writer);
        self.background_gain.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            vision_gain: Save::load(reader)?,
            odour_gain: Save::load(reader)?,
            touch_gain: Save::load(reader)?,
            background_gain: Save::load(reader)?,
        })
    }
}

impl Save for MemoryRecall {
    fn save(&self, writer: &mut Writer) {
        self.left_mv.save(writer);
        self.right_mv.save(writer);
        self.strength.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            left_mv: Save::load(reader)?,
            right_mv: Save::load(reader)?,
            strength: Save::load(reader)?,
        })
    }
}

impl Save for SpatialMemorySnapshot {
    fn save(&self, writer: &mut Writer) {
        self.position.save(writer);
        self.strength.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            position: Save::load(reader)?,
            strength: Save::load(reader)?,
        })
    }
}

impl Save for NetworkSnapshot {
    fn save(&self, writer: &mut Writer) {
        self.dt_ms.save(writer);
        self.max_delay_steps.save(writer);
        self.groups.save(writer);
        self.synapses.save(writer);
        self.v.save(writer);
        self.i_syn.save(writer);
        self.i_ext.save(writer);
        self.refractory_remaining.save(writer);
        self.last_spike_time.save(writer);
        self.spike_count.save(writer);
        self.pre_trace.save(writer);
        self.post_trace.save(writer);
        self.delay_buf.save(writer);
        self.delay_cursor.save(writer);
        self.learning.save(writer);
        self.learning_stats.save(writer);
        self.reward_trace.save(writer);
        self.last_spikes.save(writer);
        self.time_ms.save(writer);
        self.step_count.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            dt_ms: Save::load(reader)?,
            max_delay_steps: Save::load(reader)?,
            groups: Save::load(reader)?,
            synapses: Save::load(reader)?,
            v: Save::load(reader)?,
            i_syn: Save::load(reader)?,
            i_ext: Save::load(reader)?,
            refractory_remaining: Save::load(reader)?,
            last_spike_time: Save::load(reader)?,
            spike_count: Save::load(reader)?,
            pre_trace: Save::load(reader)?,
            post_trace: Save::load(reader)?,
            delay_buf: Save::load(reader)?,
            delay_cursor: Save::load(reader)?,
            learning: Save::load(reader)?,
            learning_stats: Save::load(reader)?,
            reward_trace: Save::load(reader)?,
            last_spikes: Save::load(reader)?,
            time_ms: Save::load(reader)?,
            step_count: Save::load(reader)?,
        })
    }
}

impl Save for OrganismConfig {
    fn save(&self, writer: &mut Writer) {
        self.neurons.save(writer);
        self.dt_ms.save(writer);
        self.seed.save(writer);
        self.plasticity.save(writer);
        self.body.save(writer);
        self.senses.save(writer);
        self.motor.save(writer);
        self.drive.save(writer);
        self.survival.save(writer);
        self.reward.save(writer);
        self.memory.save(writer);
        self.world.save(writer);
    }

    fn load(reader: &mut Reader<'_>) -> Result<Self, SaveError> {
        Ok(Self {
            neurons: Save::load(reader)?,
            dt_ms: Save::load(reader)?,
            seed: Save::load(reader)?,
            plasticity: Save::load(reader)?,
            body: Save::load(reader)?,
            senses: Save::load(reader)?,
            motor: Save::load(reader)?,
            drive: Save::load(reader)?,
            survival: Save::load(reader)?,
            reward: Save::load(reader)?,
            memory: Save::load(reader)?,
            world: Save::load(reader)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organism::OrganismConfig;

    fn sample_organism(neurons: usize) -> (Organism, Rng) {
        let mut config = OrganismConfig::new(neurons);
        config.world = WorldConfig::empty();
        let mut organism = build_organism(&config).unwrap();
        let mut rng = Rng::new(config.seed);
        for _ in 0..200 {
            organism.step(&mut rng).unwrap();
        }
        (organism, rng)
    }

    fn assert_same_state(a: &Organism, b: &Organism, a_rng: &Rng, b_rng: &Rng) {
        assert_eq!(a.network.snapshot(), b.network.snapshot());
        assert_eq!(a.body, b.body);
        assert_eq!(a.world.snapshot(), b.world.snapshot());
        assert_eq!(a.survival, b.survival);
        assert_eq!(a.memory.snapshot(), b.memory.snapshot());
        assert_eq!(a.readout.rates(), b.readout.rates());
        assert_eq!(a_rng.state(), b_rng.state());
        assert_eq!(a.last_frame, b.last_frame);
        assert_eq!(a.last_rates, b.last_rates);
        assert_eq!(a.last_drive, b.last_drive);
        assert_eq!(a.last_currents, b.last_currents);
        assert_eq!(a.last_collision, b.last_collision);
        assert_eq!(a.last_modulation, b.last_modulation);
        assert_eq!(a.last_memory_recall, b.last_memory_recall);
        assert_eq!(a.last_food_consumed, b.last_food_consumed);
        assert_eq!(a.last_reward, b.last_reward);
    }

    #[test]
    fn save_round_trip_resumes_deterministically() {
        let (mut organism, mut rng) = sample_organism(100);
        let bytes = save_to_bytes(&organism, &rng);
        let (mut restored, mut restored_rng) = load_from_bytes(&bytes).unwrap();
        assert_same_state(&organism, &restored, &rng, &restored_rng);

        for _ in 0..100 {
            organism.step(&mut rng).unwrap();
            restored.step(&mut restored_rng).unwrap();
        }
        assert_same_state(&organism, &restored, &rng, &restored_rng);
    }

    #[test]
    fn save_round_trip_preserves_learned_weights_and_memory() {
        let mut config = OrganismConfig::new(100);
        config.world = WorldConfig::empty();
        config.world.bounds = Bounds::centred(100.0, 100.0);
        let mut organism = build_organism(&config).unwrap();
        let mut rng = Rng::new(config.seed);
        organism.memory.remember([10.0, -20.0]);
        for _ in 0..100 {
            organism.step(&mut rng).unwrap();
        }
        let before = organism.network.weight_stats();
        let memory = organism.memory.snapshot();

        let bytes = save_to_bytes(&organism, &rng);
        let (restored, restored_rng) = load_from_bytes(&bytes).unwrap();
        assert_eq!(restored.network.weight_stats(), before);
        assert_eq!(restored.memory.snapshot(), memory);
        assert_eq!(restored_rng.state(), rng.state());
    }

    #[test]
    fn checksum_corruption_is_rejected() {
        let (organism, rng) = sample_organism(100);
        let mut bytes = save_to_bytes(&organism, &rng);
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        match load_from_bytes(&bytes) {
            Err(SaveError::ChecksumMismatch { .. }) => {}
            other => panic!("expected checksum mismatch, got {other:?}"),
        }
    }

    #[test]
    fn unknown_version_is_rejected() {
        let (organism, rng) = sample_organism(100);
        let mut bytes = save_to_bytes(&organism, &rng);
        bytes[4..6].copy_from_slice(&999u16.to_le_bytes());
        match load_from_bytes(&bytes) {
            Err(SaveError::UnsupportedVersion(999)) => {}
            other => panic!("expected version rejection, got {other:?}"),
        }
    }

    #[test]
    fn truncated_save_is_rejected() {
        let (organism, rng) = sample_organism(100);
        let bytes = save_to_bytes(&organism, &rng);
        let truncated = &bytes[..bytes.len() / 2];
        assert!(matches!(
            load_from_bytes(truncated),
            Err(SaveError::InvalidData(_)) | Err(SaveError::Truncated { .. })
        ));
    }

    #[test]
    fn wrong_magic_is_rejected() {
        let (organism, rng) = sample_organism(100);
        let mut bytes = save_to_bytes(&organism, &rng);
        bytes[0] = b'X';
        assert!(matches!(
            load_from_bytes(&bytes),
            Err(SaveError::InvalidMagic)
        ));
    }

    #[test]
    fn network_restore_rejects_mismatched_topology() {
        let (organism, rng) = sample_organism(100);
        let mut snapshot = organism.network.snapshot();
        snapshot.synapses.pop();
        let mut other = build_organism(&organism.config).unwrap();
        assert!(other.network.restore(&snapshot).is_err());
        let _ = rng;
    }

    #[test]
    fn atomic_save_falls_back_to_backup() {
        let (organism, rng) = sample_organism(100);
        let unique = format!(
            "desktop-fly-save-test-{}-{}.dfly",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        let backup = sibling(&path, ".bak");

        save_organism(&path, &organism, &rng).unwrap();
        assert!(path.exists());
        assert!(!backup.exists());

        save_organism(&path, &organism, &rng).unwrap();
        assert!(backup.exists());

        // Corrupt the main file; the loader must use the backup.
        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        std::fs::write(&path, &bytes).unwrap();

        let (loaded, loaded_rng) = load_organism(&path).unwrap();
        assert_same_state(&organism, &loaded, &rng, &loaded_rng);

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&backup);
        let _ = std::fs::remove_file(sibling(&path, ".tmp"));
    }
}

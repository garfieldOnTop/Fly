//! Deterministic pseudo-random numbers.
//!
//! The simulation deliberately avoids an external RNG dependency in phase 1.
//! `Rng` is a small xorshift64* generator seeded through SplitMix64. It is not
//! cryptographically secure, but it is fast, portable, and reproducible, which
//! is what a simulation needs.

/// Deterministic xorshift64* random number generator.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// Create a generator from a seed. Any seed, including zero, is accepted.
    pub fn new(seed: u64) -> Self {
        // SplitMix64 finalizer expands weak seeds into a well-distributed state.
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        Self {
            state: if z == 0 { 0x9E37_79B9_7F4A_7C15 } else { z },
        }
    }

    /// Current raw generator state.
    ///
    /// This is the exact value needed to resume a deterministic simulation.
    pub fn state(&self) -> u64 {
        self.state
    }

    /// Recreate a generator from a previously exported state.
    ///
    /// Returns `None` for zero, which is not a valid xorshift state.
    pub fn from_state(state: u64) -> Option<Self> {
        if state == 0 {
            None
        } else {
            Some(Self { state })
        }
    }

    /// Next raw 64-bit value.
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform `f32` in `[0, 1)`.
    pub fn next_f32(&mut self) -> f32 {
        // 24 high-quality mantissa bits are enough for f32.
        ((self.next_u64() >> 40) as f32) * (1.0 / 16_777_216.0)
    }

    /// Uniform `f32` in `[min, max)`.
    ///
    /// # Panics
    ///
    /// Panics if the bounds are not finite or `min >= max`.
    pub fn range_f32(&mut self, min: f32, max: f32) -> f32 {
        assert!(min.is_finite() && max.is_finite() && min < max);
        min + (max - min) * self.next_f32()
    }

    /// Inclusive integer range.
    ///
    /// # Panics
    ///
    /// Panics if `min > max`.
    pub fn range_u16(&mut self, min: u16, max: u16) -> u16 {
        assert!(min <= max);
        let span = u32::from(max - min) + 1;
        min + (self.next_u64() % u64::from(span)) as u16
    }

    /// Inclusive integer range.
    ///
    /// # Panics
    ///
    /// Panics if `min > max`.
    pub fn range_usize(&mut self, min: usize, max: usize) -> usize {
        assert!(min <= max);
        let span = max - min + 1;
        min + (self.next_u64() % span as u64) as usize
    }

    /// Return `true` with probability `p`.
    ///
    /// Values outside `[0, 1]` are clamped; `NaN` returns `false`.
    pub fn chance(&mut self, probability: f32) -> bool {
        if !probability.is_finite() || probability <= 0.0 {
            return false;
        }
        if probability >= 1.0 {
            return true;
        }
        self.next_f32() < probability
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_produces_same_sequence() {
        let mut a = Rng::new(1234);
        let mut b = Rng::new(1234);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    #[test]
    fn different_seeds_diverge() {
        let mut a = Rng::new(1);
        let mut b = Rng::new(2);
        assert_ne!(a.next_u64(), b.next_u64());
    }

    #[test]
    fn floats_are_in_unit_interval() {
        let mut rng = Rng::new(7);
        for _ in 0..10_000 {
            let x = rng.next_f32();
            assert!((0.0..1.0).contains(&x), "out of range: {x}");
        }
    }

    #[test]
    fn integer_ranges_are_inclusive() {
        let mut rng = Rng::new(9);
        let mut saw_min = false;
        let mut saw_max = false;
        for _ in 0..10_000 {
            let v = rng.range_u16(3, 5);
            assert!((3..=5).contains(&v));
            saw_min |= v == 3;
            saw_max |= v == 5;
        }
        assert!(saw_min && saw_max);
    }

    #[test]
    fn chance_extremes() {
        let mut rng = Rng::new(11);
        assert!(!rng.chance(0.0));
        assert!(!rng.chance(f32::NAN));
        assert!(rng.chance(1.0));
    }
}

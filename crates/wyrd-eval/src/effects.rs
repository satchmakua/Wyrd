//! The ambient effect vocabulary the interpreter can perform, kept as **data** so
//! adding an operation is a table entry rather than a new branch.
//!
//! An effect operation is written `<effect>.<op>(args)` in source, e.g.
//! `random.next_u64()`. There is no ambient authority (§9.4): the interpreter never
//! reaches for a global clock or RNG — every performance is answered by a handler,
//! and Weft is semantically the outermost handler for the ones nothing else catches
//! (§9.3).

/// One operation in the ambient vocabulary: the dotted path written in source, the
/// effect it belongs to (what lands in a `uses` row), and its arity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operation {
    /// The dotted call path, e.g. `random.next_u64`.
    pub path: &'static str,
    /// The effect this operation belongs to, as it appears in a `uses` row.
    pub effect: &'static str,
    pub arity: usize,
}

/// The operations M4 can perform.
///
/// `clock` and `random` are the ambient observations of Appendix B, virtualizable by
/// handler (§13.8) — which is exactly what makes seeded replay work. `io.print` is a
/// draft addition for console output: with no ambient stdout, printing has to be an
/// effect like any other external interaction.
pub const OPERATIONS: &[Operation] = &[
    Operation {
        path: "random.next_u64",
        effect: "random",
        arity: 0,
    },
    Operation {
        path: "random.next_int",
        effect: "random",
        arity: 1,
    },
    Operation {
        path: "clock.now",
        effect: "clock",
        arity: 0,
    },
    Operation {
        path: "io.print",
        effect: "io.print",
        arity: 1,
    },
];

/// Look up an operation by its dotted call path.
#[must_use]
pub fn lookup(path: &str) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|op| op.path == path)
}

/// Whether a dotted path names an ambient effect operation.
#[must_use]
pub fn is_operation(path: &str) -> bool {
    lookup(path).is_some()
}

/// A small, fully-specified PRNG so a seeded run is reproducible across machines and
/// releases — `SplitMix64`.
///
/// Determinism here is load-bearing: §13.2's rule is to journal the **seed and handler
/// configuration**, not every draw, and re-derive draws on replay. That is only sound
/// if the generator is fixed and portable, so it is defined here rather than pulled
/// from a dependency whose algorithm could change.
#[derive(Clone, Debug)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// The next 64-bit output.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value in `[0, bound)`, or `0` when `bound <= 0`.
    pub fn next_int(&mut self, bound: i64) -> i64 {
        if bound <= 0 {
            return 0;
        }
        #[allow(clippy::cast_possible_wrap)]
        let v = (self.next_u64() >> 1) as i64;
        v % bound
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_vocabulary_is_a_lookup_table() {
        assert_eq!(lookup("random.next_u64").unwrap().effect, "random");
        assert_eq!(lookup("io.print").unwrap().arity, 1);
        assert!(is_operation("clock.now"));
        assert!(!is_operation("api.get"));
    }

    #[test]
    fn the_prng_is_deterministic_and_seed_dependent() {
        let a: Vec<_> = (0..4).map(|_| SplitMix64::new(42).next_u64()).collect();
        let b: Vec<_> = (0..4).map(|_| SplitMix64::new(42).next_u64()).collect();
        assert_eq!(a, b, "same seed must give the same draws");
        assert_ne!(SplitMix64::new(1).next_u64(), SplitMix64::new(2).next_u64());
    }

    #[test]
    fn next_int_is_in_range_and_safe_at_zero() {
        let mut rng = SplitMix64::new(7);
        for _ in 0..50 {
            let v = rng.next_int(10);
            assert!((0..10).contains(&v), "out of range: {v}");
        }
        assert_eq!(rng.next_int(0), 0, "a zero bound must not panic");
    }
}

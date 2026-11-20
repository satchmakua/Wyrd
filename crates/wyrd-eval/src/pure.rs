//! The interpreter's pure operations on values, for compiled code to call (M20.5).
//!
//! Compiled code that holds values beyond numbers — text, lists, maps, records,
//! variants — does nothing to them itself: each operation is one of these, the same
//! functions the interpreter evaluates with, so a value comes out of compiled code as it
//! would have come out of the interpreter. None of them reaches the world.

pub use crate::ops::{binary, compound, concat, iteration_items, literal, matches, unary};
pub use crate::stdlib::{call_function, call_mutating, call_pure, is_higher_order, method};

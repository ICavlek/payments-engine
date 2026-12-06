//! Turns the raw input into transactions the engine can apply.

pub mod ids;
pub mod reader;

pub use ids::{IdError, IdRegistry};
pub use reader::read_transactions;

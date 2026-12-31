//! clauseproof core library (Rust rewrite of the legacy Python package).
//!
//! * [`basis`]   — clause pack (`{"version", "clauses": [{clause_id, path, version, text, ...}]}`)
//! * [`finding`] — `Finding` builder producing organ-core `Record` rows with clauseproof anchors
//! * [`data`]    — the 147 frozen data JSON files compiled into the binary
//! * [`packs`]   — registry metadata (slug / version / summary / input_fields) frozen from legacy
//! * [`pyutil`]  — Python-compatible small helpers shared by organs

pub mod basis;
pub mod data;
pub mod dec;
pub mod finding;
pub mod packs;
pub mod pydec;
pub mod pyutil;

pub use basis::{Basis, Clause};
pub use finding::Finding;

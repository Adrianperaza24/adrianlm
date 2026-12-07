//! Course retrieval (Phase 4b, `AdrianLM_Phase4b_Scope.md`).
//!
//! - [`chunk`] (R2): notes and transcripts → chunks with L8 anchors.
//! - [`store`] (R3): `<course>/.adrianlm/index/` on disk.
//! - [`job`] (R3): scan, change detection, embedding, checkpoints.
//! - [`commands`] (R3): `index_status`, `index_update`, `index_cancel`.
//! - Search (R4): to come.

pub mod chunk;
pub mod commands;
pub mod job;
pub mod store;

#[cfg(test)]
mod tests;

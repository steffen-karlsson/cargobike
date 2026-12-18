//! Cargobike API DTOs, OpenAPI surface and typed client.
//!
//! The single source of truth for the shapes that cross the
//! server/CLI boundary (PRD §11.2, §16's ordering rule 12): the
//! request/response DTOs, the RFC 9457 problem document, the
//! error-code vocabulary, and — later — the OpenAPI surface and a
//! typed reqwest client (behind a feature; A.14 bans `sqlx`, `dbos`,
//! `wasmtime`, `axum` here).
//!
//! A shape that crosses the HTTP boundary gets its definition in
//! this crate — the server serialises it, the CLI deserialises it;
//! a per-process hand-roll is the duplication rule 12 exists to
//! prevent.

pub mod codes;
pub mod dto;
pub mod problem;

pub use dto::{CreateReleaseRequest, CreateRequestProblem};
pub use problem::ProblemDetails;

pub mod cli;
pub use frontal_core as core;
pub mod infra;
#[cfg(kani)]
mod kani_proofs;
pub mod ui;

pub use crate::core::backend;
pub use crate::core::config;
pub use crate::core::media;
pub use crate::core::model_catalog;
pub use crate::core::model_spec;
pub use crate::core::protocol;
pub use crate::core::security;
pub use crate::infra::engine;
pub use crate::infra::session;
pub use crate::infra::transport;

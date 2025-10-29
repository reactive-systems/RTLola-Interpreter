//! # The RTLola Interpreter
//! The RTLola interpreter is a library used to evaluate RTLola specifications.
//! It is designed such that it easily integrates into your setup through highly configurable APIs.
//!
//! ## Features
//! - `queued-api` (Default): By default the library features a queued API that uses threads. If your target architecture doesn't support threads, consider disabling this feature through "default-features = false"
//! - `serde`: Enables Serde Serialization and Deserialization support for API interface structs.
//!
//! ## Usage
//! The main entrypoint of the application is the [ConfigBuilder].
//! It features multiple methods to configure the interpreter for your needs.
//! From there you can create a [Monitor] or [QueuedMonitor].
//! The main interaction points of the library.

#![forbid(unused_must_use)] // disallow discarding errors
#![warn(
    missing_docs,
    missing_debug_implementations,
    missing_copy_implementations,
    trivial_casts,
    trivial_numeric_casts,
    unsafe_code,
    unstable_features,
    unused_import_braces,
    unused_qualifications
)]

// Public exports
use std::time::Duration;

// Reexport Frontend
pub use rtlola_frontend;
pub use rtlola_frontend::mir as rtlola_mir;

pub use rtlola_io_plugins::inputs::ValueGetter;
// Serialize and Deserialize traits for serde support
pub use crate::api::monitor;
pub use crate::api::monitor::Monitor;
#[cfg(feature = "queued-api")]
pub use crate::api::queued;
#[cfg(feature = "queued-api")]
pub use crate::api::queued::QueuedMonitor;
pub use crate::configuration::config;
pub use crate::configuration::config_builder::ConfigBuilder;
pub use rtlola_io_plugins::value::{Value, ValueConvertError};

mod api;
mod closuregen;
mod configuration;
mod evaluator;
mod schedule;
mod storage;
#[cfg(test)]
mod tests;

/// The internal time representation.
pub type Time = Duration;

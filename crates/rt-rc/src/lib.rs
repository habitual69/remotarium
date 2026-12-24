//! Typed client for the rclone remote-control API.
mod client;
mod error;
mod transport;
pub mod types;

pub use client::Client;
pub use error::RcError;
pub use transport::{CallFuture, Endpoint, HttpTransport, Transport};

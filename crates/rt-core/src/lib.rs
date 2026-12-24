//! Remotarium engine: rclone process, jobs, files and storage. Never depends on a UI toolkit.
pub mod cli;
pub mod daemon;
pub mod files;
pub mod jobs;
pub mod location;
pub mod safety;
pub mod store;

pub use rt_rc as rc;

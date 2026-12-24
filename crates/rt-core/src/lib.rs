//! Remotarium engine: rclone process, jobs, files and storage. Never depends on a UI toolkit.
pub mod cli;
pub mod daemon;

pub use rt_rc as rc;

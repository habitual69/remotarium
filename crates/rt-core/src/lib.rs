//! Remotarium engine: rclone process, jobs, files and storage. Never depends on a UI toolkit.
pub mod activity;
pub mod advice;
pub mod cli;
pub mod command_line;
pub mod commands;
pub mod compare;
pub mod daemon;
pub mod export;
pub mod files;
pub mod handover;
pub mod import;
#[cfg(not(target_os = "android"))]
pub mod installer;
pub mod jobs;
pub mod live;
pub mod location;
pub mod mounts;
pub mod network;
pub mod options;
pub mod paths;
pub mod places;
pub mod preview;
pub mod proxy;
pub mod remotes;
pub mod runner;
pub mod safety;
pub mod schedule;
pub mod secrets;
pub mod shares;
pub mod store;
pub mod streams;
pub mod tally;
pub mod tasks;
pub mod two_way;
pub mod usage;

pub use rt_rc as rc;

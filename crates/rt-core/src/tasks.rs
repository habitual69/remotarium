//! Transfers saved to run again.
use crate::{
    jobs::{JobSpec, JobState},
    schedule::Schedule,
};
use serde::{Deserialize, Serialize};

pub type TaskId = i64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    /// 0 until it is saved.
    #[serde(skip)]
    pub id: TaskId,
    pub name: String,
    pub spec: JobSpec,
    #[serde(default)]
    pub last_run: Option<LastRun>,
    #[serde(default)]
    pub schedule: Option<Schedule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastRun {
    /// Seconds since 1970.
    pub at: u64,
    pub state: JobState,
    pub error: Option<String>,
}

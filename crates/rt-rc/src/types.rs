//! Shapes of rclone's replies. Unknown fields are ignored so newer versions keep working.
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[derive(Debug, Clone, Deserialize)]
pub struct Version {
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
pub struct Entry {
    pub name: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub mod_time: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    pub jobid: i64,
    #[serde(default)]
    pub execute_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStatus {
    pub finished: bool,
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub execute_id: String,
    #[serde(default)]
    pub output: serde_json::Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stats {
    pub bytes: i64,
    pub total_bytes: i64,
    pub transfers: i64,
    pub total_transfers: i64,
    pub errors: i64,
    pub speed: f64,
    pub eta: Option<f64>,
    #[serde(deserialize_with = "null_default")]
    pub transferring: Vec<Transferring>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Transferring {
    pub name: String,
    pub bytes: i64,
    pub size: i64,
    pub speed_avg: f64,
    /// Where it comes from and goes to. Empty for what is only read or written.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub src_fs: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub dst_fs: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Transferred {
    pub name: String,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub bytes: i64,
    #[serde(default)]
    pub size: i64,
    #[serde(default, rename = "srcFs")]
    pub src_fs: String,
    #[serde(default, rename = "dstFs")]
    pub dst_fs: String,
    #[serde(default)]
    pub started_at: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct About {
    pub free: Option<i64>,
    pub used: Option<i64>,
    pub total: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
pub struct Size {
    pub count: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct FsInfo {
    /// Smallest difference in file times it can store, in nanoseconds.
    pub precision: i64,
    pub features: BTreeMap<String, bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Provider {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, deserialize_with = "null_default")]
    pub options: Vec<ProviderOption>,
    #[serde(default)]
    pub hide: bool,
    /// Used in environment variable names, e.g. `RCLONE_{PREFIX}_{OPTION}`.
    #[serde(default)]
    pub prefix: String,
    /// What `rclone backend` can do with it.
    #[serde(default, deserialize_with = "null_default")]
    pub command_help: Vec<Special>,
}

/// A command that only one type of storage has.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Special {
    pub name: String,
    pub short: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ProviderOption {
    pub name: String,
    pub help: String,
    /// Limits the option to some values of `provider`, e.g. `AWS,Minio` or `!AWS`.
    #[serde(deserialize_with = "null_default")]
    pub provider: String,
    pub default_str: String,
    #[serde(deserialize_with = "null_default")]
    pub examples: Vec<Example>,
    pub hide: i64,
    pub required: bool,
    pub is_password: bool,
    pub sensitive: bool,
    pub advanced: bool,
    pub exclusive: bool,
    #[serde(rename = "Type")]
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Example {
    pub value: String,
    pub help: String,
    #[serde(deserialize_with = "null_default")]
    pub provider: String,
}

/// A step of remote setup. An empty `state` means setup is finished.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ConfigReply {
    pub state: String,
    pub option: Option<ProviderOption>,
    pub error: String,
}

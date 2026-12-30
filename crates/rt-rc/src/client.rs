use crate::{RcError, Transport, types::*};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone)]
pub struct Client(Arc<dyn Transport>);

impl Client {
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        Self(transport)
    }

    pub async fn raw(&self, path: &str, body: Value) -> Result<Value, RcError> {
        self.0.call(path, body).await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T, RcError> {
        let v = self.raw(path, body).await?;
        serde_json::from_value(v).map_err(|e| RcError::Decode(format!("{path}: {e}")))
    }

    async fn field<T: DeserializeOwned + Default>(
        &self,
        path: &str,
        body: Value,
        key: &str,
    ) -> Result<T, RcError> {
        let mut v = self.raw(path, body).await?;
        serde_json::from_value::<Option<T>>(v[key].take())
            .map(Option::unwrap_or_default)
            .map_err(|e| RcError::Decode(format!("{path}: {e}")))
    }

    pub async fn version(&self) -> Result<Version, RcError> {
        self.get("core/version", json!({})).await
    }
    pub async fn quit(&self) -> Result<(), RcError> {
        self.raw("core/quit", json!({})).await.map(drop)
    }
    pub async fn unlock_config(&self, password: &str) -> Result<(), RcError> {
        let body = json!({ "configPassword": password });
        self.raw("config/unlock", body).await.map(drop)
    }
    /// `None` removes the limit. Applies to every transfer.
    pub async fn set_total_limit(&self, rate: Option<&str>) -> Result<(), RcError> {
        let body = json!({ "rate": rate.unwrap_or("off") });
        self.raw("core/bwlimit", body).await.map(drop)
    }

    pub async fn remotes(&self) -> Result<Vec<String>, RcError> {
        self.field("config/listremotes", json!({}), "remotes").await
    }
    pub async fn dump_config(&self) -> Result<BTreeMap<String, BTreeMap<String, String>>, RcError> {
        self.get("config/dump", json!({})).await
    }
    pub async fn config_path(&self) -> Result<String, RcError> {
        self.field("config/paths", json!({}), "config").await
    }
    pub async fn providers(&self) -> Result<Vec<Provider>, RcError> {
        self.field("config/providers", json!({}), "providers").await
    }
    pub async fn create_remote(
        &self,
        name: &str,
        kind: &str,
        parameters: &BTreeMap<String, String>,
    ) -> Result<ConfigReply, RcError> {
        self.get(
            "config/create",
            json!({ "name": name, "type": kind, "parameters": parameters,
                    "opt": { "nonInteractive": true, "obscure": true } }),
        )
        .await
    }
    /// Adds one with settings that were read from another rclone, so nothing is asked.
    pub async fn put_remote(
        &self,
        name: &str,
        settings: &BTreeMap<String, String>,
    ) -> Result<(), RcError> {
        let mut parameters = settings.clone();
        let kind = parameters.remove("type").unwrap_or_default();
        let body = json!({ "name": name, "type": kind, "parameters": parameters,
                           "opt": { "nonInteractive": true, "noObscure": true } });
        self.raw("config/create", body).await.map(drop)
    }
    pub async fn update_remote(
        &self,
        name: &str,
        parameters: &BTreeMap<String, String>,
    ) -> Result<ConfigReply, RcError> {
        self.get(
            "config/update",
            json!({ "name": name, "parameters": parameters,
                    "opt": { "nonInteractive": true, "obscure": true } }),
        )
        .await
    }
    pub async fn answer_config(
        &self,
        name: &str,
        state: &str,
        result: &str,
    ) -> Result<ConfigReply, RcError> {
        self.get(
            "config/update",
            json!({ "name": name, "parameters": {},
                    "opt": { "nonInteractive": true, "continue": true, "obscure": true,
                             "state": state, "result": result } }),
        )
        .await
    }
    pub async fn delete_remote(&self, name: &str) -> Result<(), RcError> {
        let body = json!({ "name": name });
        self.raw("config/delete", body).await.map(drop)
    }

    pub async fn list(&self, fs: &str, path: &str) -> Result<Vec<Entry>, RcError> {
        let body = json!({ "fs": fs, "remote": path, "opt": { "noMimeType": true } });
        self.field("operations/list", body, "list").await
    }
    pub async fn stat(&self, fs: &str, path: &str) -> Result<Option<Entry>, RcError> {
        let body = json!({ "fs": fs, "remote": path });
        self.field("operations/stat", body, "item").await
    }
    pub async fn about(&self, fs: &str) -> Result<About, RcError> {
        self.get("operations/about", json!({ "fs": fs })).await
    }
    pub async fn info(&self, fs: &str) -> Result<FsInfo, RcError> {
        self.get("operations/fsinfo", json!({ "fs": fs })).await
    }
    pub async fn size(&self, fs: &str) -> Result<Size, RcError> {
        self.get("operations/size", json!({ "fs": fs })).await
    }
    pub async fn disks(&self) -> Result<Vec<String>, RcError> {
        self.field("core/disks", json!({}), "disks").await
    }
    /// `op` is one of the `operations/*` calls that take only `fs` and `remote`.
    pub async fn operate(&self, op: &str, fs: &str, path: &str) -> Result<(), RcError> {
        let body = json!({ "fs": fs, "remote": path });
        self.raw(&format!("operations/{op}"), body).await.map(drop)
    }
    pub async fn public_link(&self, fs: &str, path: &str) -> Result<String, RcError> {
        let body = json!({ "fs": fs, "remote": path });
        self.field("operations/publiclink", body, "url").await
    }

    pub async fn start_batch(
        &self,
        group: &str,
        inputs: Vec<Map<String, Value>>,
    ) -> Result<Started, RcError> {
        let body = json!({ "_async": true, "_group": group, "inputs": inputs });
        self.get("job/batch", body).await
    }
    pub async fn job_status(&self, jobid: i64) -> Result<JobStatus, RcError> {
        self.get("job/status", json!({ "jobid": jobid })).await
    }
    pub async fn stop_job(&self, jobid: i64) -> Result<(), RcError> {
        self.raw("job/stop", json!({ "jobid": jobid }))
            .await
            .map(drop)
    }
    pub async fn stats(&self, group: &str) -> Result<Stats, RcError> {
        self.get("core/stats", json!({ "group": group })).await
    }
    pub async fn transferred(&self, group: &str) -> Result<Vec<Transferred>, RcError> {
        let body = json!({ "group": group });
        self.field("core/transferred", body, "transferred").await
    }
}

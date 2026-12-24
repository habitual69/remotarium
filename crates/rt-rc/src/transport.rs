use crate::RcError;
use serde_json::Value;
use std::{future::Future, pin::Pin, sync::RwLock};

pub type CallFuture<'a> = Pin<Box<dyn Future<Output = Result<Value, RcError>> + Send + 'a>>;

/// How calls reach rclone. A trait so Android can use the embedded library instead of HTTP.
pub trait Transport: Send + Sync {
    fn call(&self, path: &str, body: Value) -> CallFuture<'_>;
}

#[derive(Clone)]
pub struct Endpoint {
    pub url: String,
    pub user: String,
    pub password: String,
}

/// HTTP to a local `rclone rcd`. The endpoint changes each time rclone restarts.
///
/// Uses keep-alive connections: rclone loses replies to `Connection: close` requests.
/// Nothing is retried, because a lost reply does not mean the work was not done.
#[derive(Default)]
pub struct HttpTransport {
    http: reqwest::Client,
    endpoint: RwLock<Option<Endpoint>>,
}

impl HttpTransport {
    pub fn new(endpoint: Option<Endpoint>) -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .retry(reqwest::retry::never())
            .build()
            .expect("HTTP client without TLS always builds");
        Self {
            http,
            endpoint: RwLock::new(endpoint),
        }
    }

    pub fn set_endpoint(&self, endpoint: Option<Endpoint>) {
        *self.endpoint.write().expect("endpoint lock") = endpoint;
    }
}

impl Transport for HttpTransport {
    fn call(&self, path: &str, body: Value) -> CallFuture<'_> {
        let path = path.to_owned();
        let endpoint = self.endpoint.read().expect("endpoint lock").clone();
        Box::pin(async move {
            let Some(e) = endpoint else {
                return Err(RcError::Connection("rclone is not running".into()));
            };
            let lost = |e: reqwest::Error| RcError::Connection(e.without_url().to_string());
            let reply = self
                .http
                .post(format!("{}/{path}", e.url.trim_end_matches('/')))
                .basic_auth(&e.user, Some(&e.password))
                .json(&body)
                .send()
                .await
                .map_err(lost)?;
            let status = reply.status();
            let text = reply.text().await.map_err(lost)?;
            if !status.is_success() {
                return Err(RcError::from_reply(&path, status.as_u16(), &text));
            }
            serde_json::from_str(&text).map_err(|e| RcError::Decode(e.to_string()))
        })
    }
}

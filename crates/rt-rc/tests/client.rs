use rt_rc::{Client, Endpoint, HttpTransport, RcError};
use serde_json::json;
use std::sync::Arc;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::any};

async fn setup(status: u16, body: &str) -> (MockServer, Client) {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(status).set_body_string(body))
        .mount(&server)
        .await;
    let t = HttpTransport::new(Some(Endpoint {
        url: server.uri(),
        user: "u".into(),
        password: "p".into(),
    }));
    (server, Client::new(Arc::new(t)))
}

#[tokio::test]
async fn missing_folder_maps_to_not_found() {
    let (_s, c) = setup(404, r#"{"error":"directory not found","status":404}"#).await;
    let e = c.list("al:", "nope").await.unwrap_err();
    assert!(matches!(e, RcError::NotFound(m) if m == "directory not found"));
}

#[tokio::test]
async fn error_message_is_kept_without_the_stack_trace() {
    let (_s, c) = setup(
        500,
        r#"{"error":"panic received: fatal error: no key\ngoroutine 1"}"#,
    )
    .await;
    let e = c.remotes().await.unwrap_err();
    assert!(matches!(e, RcError::Api { status: 500, message, .. } if message == "no key"));
}

#[tokio::test]
async fn malformed_reply_is_a_decode_error() {
    let (_s, c) = setup(200, "<html>").await;
    assert!(matches!(c.version().await, Err(RcError::Decode(_))));
}

#[tokio::test]
async fn never_sends_connection_close() {
    let (s, c) = setup(200, r#"{"remotes":null}"#).await;
    assert!(c.remotes().await.unwrap().is_empty());
    let r = &s.received_requests().await.unwrap()[0];
    assert_ne!(
        r.headers.get("connection").map(|v| v.as_bytes()),
        Some(&b"close"[..])
    );
    assert!(r.headers.contains_key("authorization"));
}

/// A server that accepts, reads and hangs up, as rclone can when a reply is lost.
#[tokio::test]
async fn a_change_with_a_lost_reply_is_sent_only_once() {
    use tokio::io::AsyncReadExt;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut seen = 0;
        let wait = std::time::Duration::from_millis(700);
        while let Ok(Ok((mut s, _))) = tokio::time::timeout(wait, l.accept()).await {
            seen += 1;
            let _ = s.read(&mut [0; 4096]).await;
        }
        seen
    });
    let c = Client::new(Arc::new(HttpTransport::new(Some(Endpoint {
        url,
        user: "u".into(),
        password: "p".into(),
    }))));
    let r = c.raw("operations/purge", json!({})).await;
    assert!(matches!(r, Err(RcError::Connection(_))));
    assert_eq!(server.await.unwrap(), 1);
}

#[tokio::test]
async fn calls_without_an_endpoint_fail_clearly() {
    let c = Client::new(Arc::new(HttpTransport::new(None)));
    assert!(matches!(c.version().await, Err(RcError::Connection(_))));
}

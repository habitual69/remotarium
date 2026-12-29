//! Reading a file for a quick preview.
mod common;
use common::Env;
use rt_core::{
    location::Location,
    peek::{Much, PeekError, read},
    streams::Streams,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::SeqCst},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

async fn both(env: &Env) -> (rt_core::daemon::Daemon, Streams, [Location; 2]) {
    let root = env.dir.path().to_string_lossy().replace('\\', "/");
    let config = format!("[mine]\ntype = alias\nremote = {root}\n");
    std::fs::write(env.rclone.config.as_ref().unwrap(), config).unwrap();
    let daemon = env.daemon().await;
    let streams = Streams::new(daemon.client());
    let here = Location::local(&env.dir.path().join("in"));
    (daemon, streams, [here, Location::remote("mine").join("in")])
}

#[tokio::test]
async fn files_are_read_here_and_from_a_remote() {
    let env = Env::new();
    let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
    env.file("in/a b #1 100% é.bin", &data);
    env.file("in/empty.txt", b"");
    let (_daemon, streams, places) = both(&env).await;
    for at in &places {
        let name = "a b #1 100% é.bin";
        let all = read(&streams, at, name, Much::All(300_000)).await.unwrap();
        assert!(all == data, "{} of {}", all.len(), data.len());
        let some = read(&streams, at, name, Much::Start(1000)).await.unwrap();
        assert!(some == data[..1000]);
        let r = read(&streams, at, name, Much::All(299_999)).await;
        assert!(matches!(r, Err(PeekError::TooLarge)), "{r:?}");
        for much in [Much::All(10), Much::Start(10)] {
            let none = read(&streams, at, "empty.txt", much).await.unwrap();
            assert_eq!(none, b"");
        }
        assert!(read(&streams, at, "missing", Much::All(10)).await.is_err());
    }
}

/// Answers every request with what `reply` makes of the first byte asked for.
async fn server(reply: impl Fn(usize, usize) -> Vec<u8> + Send + Sync + 'static) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/x", l.local_addr().unwrap());
    let n = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let mut head = vec![];
            while !head.ends_with(b"\r\n\r\n") {
                head.push(s.read_u8().await.unwrap());
            }
            let head = String::from_utf8(head).unwrap().to_lowercase();
            let from = head.split("bytes=").nth(1).unwrap();
            let from = from.split('-').next().unwrap().parse().unwrap();
            let _ = s.write_all(&reply(n.fetch_add(1, SeqCst), from)).await;
            let _ = s.shutdown().await;
            let _ = s.read(&mut [0; 16]).await;
        }
    });
    url
}

fn part(all: &[u8], from: usize, cut: usize) -> Vec<u8> {
    let (n, end) = (all.len(), all.len() - 1);
    let mut r = format!(
        "HTTP/1.1 206 x\r\nContent-Range: bytes {from}-{end}/{n}\r\nContent-Length: {}\r\n\r\n",
        n - from
    )
    .into_bytes();
    r.extend(&all[from..(from + cut).min(n)]);
    r
}

#[tokio::test]
async fn a_broken_connection_goes_on_where_it_was() {
    let data: Vec<u8> = (0..100_000u32).map(|i| (i % 253) as u8).collect();
    let d = data.clone();
    let url = server(move |_, from| part(&d, from, 9000)).await;
    let all = rt_core::peek::from_address(&url, Much::All(1 << 20)).await;
    assert!(all.unwrap() == data);
}

#[tokio::test]
async fn a_file_that_changes_is_not_mixed() {
    let url = server(|n, from| part(&vec![n as u8; 50_000 + n], from, 9000)).await;
    let r = rt_core::peek::from_address(&url, Much::All(1 << 20)).await;
    assert!(matches!(r, Err(PeekError::Changed)), "{r:?}");
}

#[tokio::test]
async fn a_dead_connection_is_given_up() {
    let url = server(|_, _| vec![]).await;
    assert!(
        rt_core::peek::from_address(&url, Much::All(10))
            .await
            .is_err()
    );
}

/// As for documents that a service makes only when they are read.
#[tokio::test]
async fn a_size_may_be_unknown() {
    let answer = |_, _| {
        let mut r = b"HTTP/1.1 200 x\r\nConnection: close\r\n\r\n".to_vec();
        r.extend([b'x'; 5000]);
        r
    };
    let url = server(answer).await;
    let get = |much| rt_core::peek::from_address(&url, much);
    assert_eq!(get(Much::All(5000)).await.unwrap().len(), 5000);
    assert_eq!(get(Much::Start(70)).await.unwrap().len(), 70);
    let r = get(Much::All(4999)).await;
    assert!(matches!(r, Err(PeekError::TooLarge)), "{r:?}");
}

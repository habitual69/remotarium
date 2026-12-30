//! Two computers that get to know each other.
#![cfg(not(target_os = "android"))]
use rt_core::link::{Caller, Guest, Host, How, LinkError, Nearby, hear, hear_as, say, say_as};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tempfile::TempDir;
use tokio::{sync::mpsc, time::timeout};

struct Server {
    host: Arc<Host>,
    guests: mpsc::Receiver<Guest>,
    data: TempDir,
}

fn how(version: u32, announce: bool) -> How {
    How {
        port: 0,
        announce,
        version,
    }
}

fn server(announce: bool) -> Server {
    let data = tempfile::tempdir().unwrap();
    let (host, guests) = Host::open(data.path(), how(1, announce)).unwrap();
    Server { host, guests, data }
}

impl Server {
    fn at(&self) -> [SocketAddr; 1] {
        [([127, 0, 0, 1], self.host.port()).into()]
    }
}

fn caller() -> (Caller, TempDir) {
    let data = tempfile::tempdir().unwrap();
    (Caller::new(data.path(), 1).unwrap(), data)
}

#[tokio::test]
async fn a_code_pairs_once_and_the_key_counts_from_then_on() {
    let mut s = server(false);
    let (me, _data) = caller();
    let key = s.host.key().to_owned();
    let before = me.call(&s.at(), &key).await;
    assert_eq!(before.err(), Some(LinkError::Unpaired));

    let code = s.host.let_in().unwrap();
    // However it is typed.
    let typed = code.to_lowercase().replace('-', " ");
    let link = me.pair(&s.at(), &typed).await.unwrap();
    assert_eq!((&link.peer.key, link.peer.name.is_empty()), (&key, false));
    assert_eq!(s.host.devices().len(), 1);

    // They can talk.
    let guest = s.guests.recv().await.unwrap();
    let (mut send, mut recv) = link.open(&"greeting", 0).await.unwrap();
    say(&mut send, &[7; 300_000]).await.unwrap();
    let (what, mut back, mut from) = guest.accept::<String>().await.unwrap();
    assert_eq!(what, "greeting");
    assert_eq!(hear(&mut from, 300_000).await.unwrap(), [7; 300_000]);
    say_as(&mut back, &42).await.unwrap();
    assert_eq!(hear_as::<i32>(&mut recv).await.unwrap(), 42);

    // Nobody else gets in with the same code.
    let (other, _data) = caller();
    let again = other.pair(&s.at(), &code).await;
    assert_eq!(again.err(), Some(LinkError::Closed));

    link.close();
    me.call(&s.at(), &key).await.unwrap();
    assert!(s.guests.recv().await.is_some());
}

#[tokio::test]
async fn wrong_codes_close_the_door() {
    let s = server(false);
    let (me, _data) = caller();
    let nobody_asked = me.pair(&s.at(), "ABCD-EFGH-JKLM").await;
    assert_eq!(nobody_asked.err(), Some(LinkError::Closed));
    let code = s.host.let_in().unwrap();
    for _ in 0..5 {
        let wrong = me.pair(&s.at(), "ABCD-EFGH-JKLM").await;
        assert_eq!(wrong.err(), Some(LinkError::WrongCode));
    }
    let late = me.pair(&s.at(), &code).await;
    assert_eq!(late.err(), Some(LinkError::Closed));
    assert!(s.host.devices().is_empty());
}

#[tokio::test]
async fn a_forgotten_device_is_shut_out_at_once() {
    let mut s = server(false);
    let (me, _data) = caller();
    let link = me.pair(&s.at(), &s.host.let_in().unwrap()).await.unwrap();
    s.guests.recv().await.unwrap();
    s.host.forget(|_| true).unwrap();
    let end = timeout(Duration::from_secs(5), link.connection.closed()).await;
    assert!(end.is_ok());
    let again = me.call(&s.at(), s.host.key()).await;
    assert_eq!(again.err(), Some(LinkError::Unpaired));
}

#[tokio::test]
async fn pairs_stay_after_a_restart() {
    let mut s = server(false);
    let (me, _data) = caller();
    let link = me.pair(&s.at(), &s.host.let_in().unwrap()).await.unwrap();
    s.guests.recv().await.unwrap();
    let key = link.peer.key;
    s.host.close();
    let (host, _guests) = Host::open(s.data.path(), how(1, false)).unwrap();
    let at = [SocketAddr::from(([127, 0, 0, 1], host.port()))];
    me.call(&at, &key).await.unwrap();
}

#[tokio::test]
async fn somebody_else_at_the_address_learns_nothing() {
    let (real, false_one) = (server(false), server(false));
    let (me, _data) = caller();
    let answer = me.call(&false_one.at(), real.host.key()).await;
    assert_eq!(answer.err(), Some(LinkError::Impostor));
    // The right one among several addresses is found.
    let code = real.host.let_in().unwrap();
    me.pair(&real.at(), &code).await.unwrap();
    let both = [false_one.at(), real.at()].concat();
    me.call(&both, real.host.key()).await.unwrap();
}

#[tokio::test]
async fn other_versions_are_told_apart() {
    let s = server(false);
    let data = tempfile::tempdir().unwrap();
    for (version, older) in [(2, true), (0, false)] {
        let me = Caller::new(data.path(), version).unwrap();
        match me.pair(&s.at(), &s.host.let_in().unwrap()).await.err() {
            Some(LinkError::TheyAreOlder(_)) => assert!(older),
            Some(LinkError::TheyAreNewer(_)) => assert!(!older),
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn nobody_there_is_told_in_time() {
    let (me, _data) = caller();
    let begun = std::time::Instant::now();
    let nobody = me.call(&[([127, 0, 0, 1], 9).into()], "x").await;
    assert_eq!(nobody.err(), Some(LinkError::Unreachable));
    assert!(begun.elapsed() < Duration::from_secs(12));
}

/// Uses the network of this computer, which build machines may not have.
#[tokio::test]
#[ignore = "needs a network that lets multicast through"]
async fn computers_find_each_other_by_name() {
    let s = server(true);
    let nearby = Nearby::look().unwrap();
    let mut found = nearby.found();
    let mine = |all: &Vec<rt_core::link::Found>| all.iter().any(|f| f.is(s.host.key()));
    let seen = timeout(Duration::from_secs(15), found.wait_for(mine)).await;
    let all = seen.expect("not found").unwrap().clone();
    let it = all.iter().find(|f| f.is(s.host.key())).unwrap();
    assert_eq!(it.name, s.host.name());
    let (me, _data) = caller();
    let code = s.host.let_in().unwrap();
    me.pair(&it.addresses, &code).await.unwrap();
    s.host.close();
    let gone = found.wait_for(|all| !mine(all));
    assert!(timeout(Duration::from_secs(15), gone).await.is_ok());
}

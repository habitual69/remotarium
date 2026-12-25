mod common;
use common::Env;
use rt_core::{
    daemon::Daemon,
    rc::types::Provider,
    remotes::{RemoteError, Remotes, Step},
};
use std::collections::BTreeMap;

struct Setup {
    env: Env,
    _daemon: Daemon,
    remotes: Remotes,
    providers: Vec<Provider>,
}

async fn setup(config: &str) -> Setup {
    let env = Env::new();
    std::fs::write(env.rclone.config.as_ref().unwrap(), config).unwrap();
    let daemon = env.daemon().await;
    let remotes = Remotes::new(
        daemon.client(),
        env.rclone.clone(),
        env.dir.path().join("backups"),
    );
    let providers = remotes.providers().await.unwrap();
    Setup {
        env,
        _daemon: daemon,
        remotes,
        providers,
    }
}

impl Setup {
    fn provider(&self, name: &str) -> &Provider {
        self.providers.iter().find(|p| p.name == name).unwrap()
    }
    fn config(&self) -> String {
        std::fs::read_to_string(self.env.rclone.config.as_ref().unwrap()).unwrap()
    }
    fn backups(&self) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(self.env.dir.path().join("backups")) else {
            return vec![];
        };
        dir.flatten()
            .map(|f| std::fs::read_to_string(f.path()).unwrap())
            .collect()
    }
}

fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

const OLD: &str = "[old]\ntype = alias\nremote = /somewhere\n";

#[tokio::test]
async fn simple_remote_is_created_with_an_obscured_password() {
    let s = setup(OLD).await;
    let v = values(&[("remote", "old:secret"), ("password", "hunter2")]);
    let (_, step) = s
        .remotes
        .create("vault", s.provider("crypt"), &v)
        .await
        .unwrap();
    assert_eq!(step, Step::Done);
    assert!(s.config().contains("[vault]") && !s.config().contains("hunter2"));
    let names: Vec<_> = s
        .remotes
        .list()
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.name, r.kind))
        .collect();
    assert_eq!(
        names,
        [
            ("old".into(), "alias".into()),
            ("vault".into(), "crypt".into())
        ]
    );
}

#[tokio::test]
async fn cancel_removes_only_a_remote_we_created() {
    let s = setup(OLD).await;
    let (w, step) = s
        .remotes
        .create("gd", s.provider("dropbox"), &values(&[]))
        .await
        .unwrap();
    assert_eq!(step, Step::SignIn);
    assert!(s.config().contains("[gd]"));
    w.cancel().await.unwrap();
    assert!(!s.config().contains("[gd]") && s.config().contains("[old]"));

    let taken = s
        .remotes
        .create("old", s.provider("dropbox"), &values(&[]))
        .await;
    assert!(matches!(taken, Err(RemoteError::Exists(_))));
    assert!(s.config().contains("/somewhere"));
}

#[tokio::test]
async fn a_token_finishes_sign_in() {
    let s = setup("").await;
    let (mut w, step) = s
        .remotes
        .create("db", s.provider("dropbox"), &values(&[]))
        .await
        .unwrap();
    assert_eq!(step, Step::SignIn);
    let token = r#"{"access_token":"x","token_type":"bearer","expiry":"0001-01-01T00:00:00Z"}"#;
    assert_eq!(w.answer(token).await.unwrap(), Step::Done);
    assert!(s.config().contains("\"access_token\":\"x\""));
}

#[tokio::test]
async fn sign_in_reports_the_page_and_can_be_abandoned() {
    let s = setup("").await;
    let v = values(&[("client_id", "MYID"), ("client_secret", "MYSECRET")]);
    let (mut w, _) = s
        .remotes
        .create("db", s.provider("dropbox"), &v)
        .await
        .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::select! {
        r = w.sign_in(|url| tx.send(url).unwrap()) => panic!("ended early: {r:?}"),
        url = rx.recv() => assert!(url.unwrap().starts_with("http://127.0.0.1:53682/auth?state=")),
    }
    // The port is free again, so another attempt can start.
    for _ in 0..50 {
        if std::net::TcpListener::bind("127.0.0.1:53682").is_ok() {
            w.cancel().await.unwrap();
            assert!(!s.config().contains("[db]"));
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("sign-in is still running");
}

#[tokio::test]
async fn editing_never_deletes_on_cancel() {
    let s = setup("[gd]\ntype = drive\nscope = drive\ntoken = {\"access_token\":\"x\",\"expiry\":\"2020-01-01T00:00:00Z\"}\n").await;
    let v = values(&[("scope", "drive.readonly")]);
    let (w, step) = s.remotes.edit("gd", s.provider("drive"), &v).await.unwrap();
    // Which question comes first depends on the rclone version.
    assert!(matches!(step, Step::Ask { .. }));
    w.cancel().await.unwrap();
    assert!(s.config().contains("drive.readonly") && s.config().contains("access_token"));
}

#[tokio::test]
async fn config_is_backed_up_before_first_change() {
    let s = setup(OLD).await;
    assert!(s.backups().is_empty());
    let v = values(&[("remote", "/x")]);
    s.remotes
        .create("one", s.provider("alias"), &v)
        .await
        .unwrap();
    s.remotes.delete("old").await.unwrap();
    assert_eq!(s.backups(), [OLD]);
}

#[tokio::test]
async fn bad_names_change_nothing() {
    let s = setup(OLD).await;
    for bad in ["", "a:b", "-x"] {
        let r = s
            .remotes
            .create(bad, s.provider("alias"), &values(&[]))
            .await;
        assert!(matches!(r, Err(RemoteError::Name(_))));
    }
    assert_eq!(s.config(), OLD);
}

#[tokio::test]
async fn an_edited_remote_uses_its_new_settings_at_once() {
    let s = setup("").await;
    s.env.file("one/a.txt", b"");
    s.env.file("two/b.txt", b"");
    let path = |p: &str| {
        s.env
            .dir
            .path()
            .join(p)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let config = format!("[mine]\ntype = alias\nremote = {}\n", path("one"));
    std::fs::write(s.env.rclone.config.as_ref().unwrap(), config).unwrap();
    let client = s._daemon.client();
    assert_eq!(client.list("mine:", "").await.unwrap()[0].name, "a.txt");
    let v = values(&[("remote", &path("two"))]);
    let (_, step) = s
        .remotes
        .edit("mine", s.provider("alias"), &v)
        .await
        .unwrap();
    assert_eq!(step, Step::Done);
    assert_eq!(client.list("mine:", "").await.unwrap()[0].name, "b.txt");
}

#[tokio::test]
async fn encrypting_keeps_the_remotes_and_a_backup() {
    let s = setup(OLD).await;
    let r = s.remotes.encrypt(Some("p w\u{e9}")).await;
    r.unwrap();
    assert!(s.config().contains("RCLONE_ENCRYPT_V") && !s.config().contains("alias"));
    assert!(s.remotes.is_encrypted().await.unwrap());
    assert_eq!(s.backups(), [OLD]);

    // A new rclone with that password reads it.
    let rclone = s.env.rclone.clone();
    rclone.config_password.set(Some("p w\u{e9}".into()));
    let d = s.env.daemon().await;
    let again = Remotes::new(d.client(), rclone.clone(), s.env.dir.path().join("backups"));
    assert_eq!(again.list().await.unwrap()[0].name, "old");
    again.encrypt(Some("other")).await.unwrap();
    // The old password is of no use any more, also not to remove the new one.
    assert!(matches!(
        again.encrypt(None).await,
        Err(RemoteError::Encryption(_))
    ));
    rclone.config_password.set(Some("other".into()));
    again.encrypt(None).await.unwrap();
    // rclone writes the line ends of this system.
    let config = s.config().replace("\r\n", "\n");
    assert_eq!(config.trim(), OLD.trim());
    assert!(!again.is_encrypted().await.unwrap());
}

#[tokio::test]
async fn empty_passwords_change_nothing() {
    let s = setup(OLD).await;
    for bad in ["", " ", "a\nb", " a", "a ", "a\u{a0}", "a\tb"] {
        assert!(s.remotes.encrypt(Some(bad)).await.is_err(), "{bad:?}");
    }
    assert_eq!((s.config().as_str(), s.backups().len()), (OLD, 0));
}

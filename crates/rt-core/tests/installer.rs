use rt_core::{installer::*, proxy::Proxy};
use sha2::{Digest, Sha256};
use std::{io::Write, path::Path};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{path, path_regex},
};
use zip::{ZipWriter, write::SimpleFileOptions};

const EXE: &str = if cfg!(windows) {
    "rclone.exe"
} else {
    "rclone"
};

fn os_arch() -> String {
    let os = std::env::consts::OS.replace("macos", "osx");
    let arch = std::env::consts::ARCH
        .replace("x86_64", "amd64")
        .replace("aarch64", "arm64");
    format!("{os}-{arch}")
}

fn zip(entries: &[(String, &[u8])]) -> Vec<u8> {
    let mut z = ZipWriter::new(std::io::Cursor::new(vec![]));
    for (name, data) in entries {
        z.start_file(name.as_str(), SimpleFileOptions::default())
            .unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}

async fn serve(archive: Vec<u8>, sum: Option<&str>) -> MockServer {
    let real: String = Sha256::digest(&archive)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let sums = format!(
        "{}  rclone-v9.9.9-{}.zip\n",
        sum.unwrap_or(&real),
        os_arch()
    );
    let s = MockServer::start().await;
    for (path, body) in [
        ("version.txt$", b"rclone v9.9.9\n".to_vec()),
        ("/v9.9.9/SHA256SUMS$", sums.into_bytes()),
        ("/v9.9.9/rclone-.*zip$", archive),
    ] {
        let reply = ResponseTemplate::new(200).set_body_bytes(body);
        Mock::given(path_regex(path))
            .respond_with(reply)
            .mount(&s)
            .await;
    }
    s
}

fn files(dir: &Path) -> Vec<String> {
    let all = std::fs::read_dir(dir).unwrap().flatten();
    all.map(|f| f.file_name().to_string_lossy().into_owned())
        .collect()
}

/// A folder that already holds a copy, which every failure must leave alone.
fn with_previous() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join(EXE), "previous").unwrap();
    d
}
fn assert_untouched(d: &Path) {
    assert_eq!(files(d), [EXE]);
    assert_eq!(std::fs::read_to_string(d.join(EXE)).unwrap(), "previous");
}

#[tokio::test]
async fn checksum_mismatch_installs_nothing() {
    let entry = format!("rclone-v9.9.9-{}/{EXE}", os_arch());
    let s = serve(zip(&[(entry, b"evil")]), Some(&"0".repeat(64))).await;
    let d = with_previous();
    let r = install(&s.uri(), d.path(), &Proxy::default(), |_, _| {}).await;
    assert!(matches!(r, Err(InstallError::Checksum)));
    assert_untouched(d.path());
}

#[tokio::test]
async fn a_program_that_does_not_run_is_not_installed() {
    let entry = format!("rclone-v9.9.9-{}/{EXE}", os_arch());
    let s = serve(zip(&[(entry, b"not a program")]), None).await;
    let d = with_previous();
    let r = install(&s.uri(), d.path(), &Proxy::default(), |_, _| {}).await;
    assert!(matches!(r, Err(InstallError::DoesNotRun)), "{r:?}");
    assert_untouched(d.path());
}

#[tokio::test]
async fn archive_paths_cannot_escape_target() {
    let s = serve(
        zip(&[(format!("../{EXE}"), b"evil"), ("../../x".into(), b"evil")]),
        None,
    )
    .await;
    let d = tempfile::tempdir().unwrap();
    let inner = d.path().join("inner");
    let r = install(&s.uri(), &inner, &Proxy::default(), |_, _| {}).await;
    assert!(matches!(r, Err(InstallError::Download(_))));
    assert_eq!(files(d.path()), ["inner"]);
    assert!(files(&inner).is_empty());
}

#[tokio::test]
async fn interrupted_download_keeps_previous_binary() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let mut b = [0; 4096];
            let n = s.read(&mut b).await.unwrap();
            let ask = String::from_utf8_lossy(&b[..n]).into_owned();
            let sums = format!("{}  rclone-v9.9.9-{}.zip\n", "0".repeat(64), os_arch());
            let (len, body) = if ask.contains("version.txt") {
                (14, "rclone v9.9.9\n".to_owned())
            } else if ask.contains("SHA256SUMS") {
                (sums.len(), sums)
            } else {
                (100_000, "only the start".to_owned())
            };
            let head =
                format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {len}\r\n\r\n");
            s.write_all(format!("{head}{body}").as_bytes())
                .await
                .unwrap();
            // Windows sometimes drops the answer if we hang up first.
            let _ = s.shutdown().await;
            let _ = s.read(&mut b).await;
        }
    });
    let d = with_previous();
    let r = install(&base, d.path(), &Proxy::default(), |_, _| {}).await;
    assert!(matches!(r, Err(InstallError::Download(_))), "{r:?}");
    assert_untouched(d.path());
}

#[tokio::test]
async fn setting_wins_over_path() {
    let d = tempfile::tempdir().unwrap();
    let bad = d.path().join("nothing-here");
    let r = locate(Some(bad.clone()), &[d.path().into()]).await;
    assert_eq!(r, Located::Broken(bad));
    let real = std::env::var_os("RCLONE_BIN").unwrap_or("rclone".into());
    let r = locate(Some(real.clone().into()), &[d.path().into()]).await;
    assert!(matches!(r, Located::Found(b) if b.path == Path::new(&real)));
}

/// Windows refuses to overwrite a program that runs.
#[tokio::test]
async fn a_running_copy_is_updated() {
    let real = std::env::var_os("RCLONE_BIN").expect("set RCLONE_BIN to a file");
    let program = std::fs::read(&real).unwrap();
    let entry = format!("rclone-v9.9.9-{}/{EXE}", os_arch());
    let s = serve(zip(&[(entry, &program)]), None).await;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(EXE);
    std::fs::copy(&real, &path).unwrap();
    let mut running = std::process::Command::new(&path)
        .args(["rcd", "--rc-addr=127.0.0.1:0", "--rc-no-auth"])
        .env("RCLONE_CONFIG", d.path().join("rclone.conf"))
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..2 {
        let r = install(&s.uri(), d.path(), &Proxy::default(), |_, _| {}).await;
        assert_eq!(r.unwrap().path, path);
    }
    assert!(running.try_wait().unwrap().is_none());
    running.kill().unwrap();
    running.wait().unwrap();
}

/// Needs the internet: `cargo test -- --ignored downloads_the_real_rclone`
#[tokio::test]
#[ignore]
async fn downloads_the_real_rclone() {
    let d = tempfile::tempdir().unwrap();
    let last = std::sync::atomic::AtomicU64::new(0);
    let b = install(DOWNLOADS, d.path(), &Proxy::default(), |n, total| {
        assert!(total.is_some());
        last.store(n, std::sync::atomic::Ordering::Relaxed);
    })
    .await
    .unwrap();
    assert!(b.version.starts_with("v1.") && b.path.is_file());
    assert!(last.into_inner() > 10_000_000);
    assert_eq!(files(d.path()), [EXE]);
    assert_eq!(
        locate(Some(b.path.clone()), &[d.path().into()]).await,
        Located::Found(b)
    );
}

#[tokio::test]
async fn a_newer_release_is_found() {
    let server = MockServer::start().await;
    let answer = |url: &str| {
        let body = serde_json::json!({ "tag_name": "v9.0.0", "html_url": url });
        ResponseTemplate::new(200).set_body_json(body)
    };
    for (name, url) in [("a/good", "https://example.com/r"), ("a/bad", "file:///x")] {
        Mock::given(path(format!("/{name}/release.json")))
            .respond_with(answer(url))
            .mount(&server)
            .await;
    }
    let ask = async |name| {
        let url = format!("{}/{name}/release.json", server.uri());
        app_release(&url, &Proxy::default()).await
    };
    let found = ask("a/good").await.unwrap();
    assert_eq!(found, ("v9.0.0".into(), "https://example.com/r".into()));
    assert!(ask("a/bad").await.is_err() && ask("a/none").await.is_err());
}

mod common;
use common::Env;
use rt_core::options::{Catalog, FILTERS, OptionError, Options};
use serde_json::json;

#[tokio::test]
async fn every_option_reaches_rclone() {
    let env = Env::new();
    let daemon = env.daemon().await;
    let client = daemon.client();
    let catalog = Catalog::load(&client).await.unwrap();
    // One that is missing here would be ignored for single files. Older versions have fewer.
    let theirs = catalog.filters();
    let unknown: Vec<_> = theirs
        .iter()
        .filter(|f| !FILTERS.contains(&&***f))
        .collect();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert!(theirs.len() >= FILTERS.len() - 1, "{theirs:?}");
    let text = "--max-depth 3 --checksum --transfers 2 --exclude *.tmp \
                --exclude \"a b/**\" --min-size 1k --max-age 3d --delete-excluded \
                --metadata-exclude x=y --max-delete 10";
    let options = Options::parse(text).unwrap();
    let (config, filter) = catalog.confirmed(&client, &options).await.unwrap();
    let body = json!({ "_config": config, "_filter": filter });
    let used = client.raw("options/local", body).await.unwrap();
    let (c, f) = (&used["config"], &used["filter"]);
    assert_eq!(c["MaxDepth"], 3);
    assert_eq!(c["CheckSum"], true);
    assert_eq!(c["Transfers"], 2);
    assert_eq!(c["MaxDelete"], 10);
    assert_eq!(f["ExcludeRule"], json!(["*.tmp", "a b/**"]));
    assert_eq!(f["MinSize"], 1024);
    assert_eq!(f["DeleteExcluded"], true);
    assert_eq!(f["MetaRules"]["ExcludeRule"], json!(["x=y"]));
}

#[tokio::test]
async fn options_that_cannot_work_are_refused() {
    let env = Env::new();
    let daemon = env.daemon().await;
    let client = daemon.client();
    let catalog = Catalog::load(&client).await.unwrap();
    let check = async |text: &str| {
        let o = Options::parse(text).unwrap();
        catalog.confirmed(&client, &o).await.unwrap_err()
    };
    assert!(matches!(check("--exclud x").await, OptionError::Unknown(n) if n == "exclud"));
    assert!(matches!(
        check("--drive-chunk-size 8M").await,
        OptionError::Unknown(_)
    ));
    assert!(matches!(
        check("--bwlimit 1M").await,
        OptionError::Refused(..)
    ));
    assert!(matches!(
        check("--max-depth deep").await,
        OptionError::Value(..)
    ));
    assert!(matches!(
        check("--min-size junk").await,
        OptionError::Rejected(_)
    ));
}

/// rclone accepts these for one transfer, but reads them only when it starts. Others change
/// its log, which previews are read from.
#[tokio::test]
async fn options_for_all_of_rclone_are_refused() {
    let env = Env::new();
    let daemon = env.daemon().await;
    let catalog = Catalog::load(&daemon.client()).await.unwrap();
    for text in [
        "--progress",
        "--use-json-log=false",
        "--log-level DEBUG",
        "--stats-one-line",
        "--dump headers",
        "--tpslimit 1",
        "--contimeout 5s",
        "--timeout 5s",
        "--user-agent x",
        "--http-proxy http://u:p@h",
        "--no-check-certificate",
    ] {
        let e = catalog.request(&Options::parse(text).unwrap()).unwrap_err();
        assert!(matches!(e, OptionError::Refused(..)), "{text}: {e}");
    }
}

#[tokio::test]
async fn options_for_everything_reach_rclone() {
    use rt_core::options::{accepted, everywhere};
    let mut env = Env::new();
    let good = Options::parse("--tpslimit 7 --drive-chunk-size=64M").unwrap();
    accepted(&env.rclone, &good).await.unwrap();
    let vars = everywhere(&good).unwrap();
    assert_eq!(vars[0], ("RCLONE_TPSLIMIT".into(), "7".into()));
    env.rclone.env.extend(vars);
    let d = env.daemon().await;
    let all: serde_json::Value = d
        .client()
        .raw("options/get", serde_json::json!({}))
        .await
        .unwrap();
    assert_eq!(all["main"]["TPSLimit"], 7.0);
    for bad in ["--tpslimits 7", "--tpslimit seven"] {
        let bad = Options::parse(bad).unwrap();
        assert!(accepted(&env.rclone, &bad).await.is_err());
    }
    for bad in [
        "--dry-run",
        "--rc-addr :80",
        "--exclude x",
        "--log-file x",
        "--config x",
        "--client-pass x",
        "--retries 1 --retries 2",
        "--max-delete 5",
    ] {
        assert!(everywhere(&Options::parse(bad).unwrap()).is_err(), "{bad}");
    }
}

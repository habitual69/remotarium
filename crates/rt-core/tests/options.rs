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
    let text = "--max-depth 3 --checksum --contimeout 7s --transfers 2 --exclude *.tmp \
                --exclude \"a b/**\" --min-size 1k --max-age 3d --delete-excluded \
                --metadata-exclude x=y --tpslimit 2.5 --max-delete 10";
    let options = Options::parse(text).unwrap();
    let (config, filter) = catalog.confirmed(&client, &options).await.unwrap();
    let body = json!({ "_config": config, "_filter": filter });
    let used = client.raw("options/local", body).await.unwrap();
    let (c, f) = (&used["config"], &used["filter"]);
    assert_eq!(c["MaxDepth"], 3);
    assert_eq!(c["CheckSum"], true);
    assert_eq!(c["ConnectTimeout"], 7_000_000_000_i64);
    assert_eq!(c["Transfers"], 2);
    assert_eq!(c["TPSLimit"], 2.5);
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

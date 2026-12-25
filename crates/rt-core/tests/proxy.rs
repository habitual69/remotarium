//! rclone goes through the proxy. Our own calls to it on this computer do not.
mod common;
use common::Env;
use rt_core::{installer, proxy::Proxy, secrets::*, store::Store};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, path},
};

fn proxy(server: &MockServer) -> Proxy {
    Proxy {
        address: server.uri(),
        except: String::new(),
        user: "me@work".into(),
        password: "p:1/%".into(),
    }
}

#[tokio::test]
async fn everything_but_our_own_calls_uses_the_proxy() {
    let server = MockServer::start().await;
    // base64 of `me@work:p:1/%`
    let login = header("proxy-authorization", "Basic bWVAd29yazpwOjEvJQ==");
    let page = "<html><body><a href=\"file.txt\">file.txt</a></body></html>";
    let page = ResponseTemplate::new(200).set_body_raw(page, "text/html");
    Mock::given(path("/files/"))
        .and(login)
        .respond_with(page)
        .mount(&server)
        .await;
    let version = ResponseTemplate::new(200).set_body_string("rclone v9.9.9\n");
    Mock::given(path("/version.txt"))
        .respond_with(version)
        .mount(&server)
        .await;

    let mut env = Env::new();
    let config = "[web]\ntype = http\nurl = http://somewhere.invalid/files/\nno_head = true\n";
    std::fs::write(env.rclone.config.as_ref().unwrap(), config).unwrap();
    env.rclone.env.extend(proxy(&server).env());
    let d = env.daemon().await;
    let list = d.client().list("web:", "").await.unwrap();
    assert_eq!(list[0].name, "file.txt");
    let seen = server.received_requests().await.unwrap();
    assert!(seen.iter().all(|r| r.url.path() == "/files/"), "{seen:?}");

    let base = "http://somewhere.invalid";
    let new = installer::latest(base, &proxy(&server)).await.unwrap();
    assert_eq!(new, "v9.9.9");
}

#[test]
fn addresses_are_checked() {
    let problem = |address: &str| {
        let address = address.into();
        Proxy {
            address,
            ..Default::default()
        }
        .problem()
    };
    for good in [
        "",
        "http://p:80",
        "socks5://[::1]:1080",
        "https://p.example:3128/",
    ] {
        assert_eq!(problem(good), None, "{good}");
    }
    for bad in [
        "p:80",
        "http://p",
        "http://a:b@p:80",
        "http://p:80/x",
        "ftp://p:1",
        "http://:80",
    ] {
        assert!(problem(bad).is_some(), "{bad}");
    }
}

#[tokio::test]
async fn a_proxy_login_is_not_in_the_database() {
    let server = MockServer::start().await;
    let (store, secrets) = (Store::in_memory().unwrap(), Session::default());
    let p = proxy(&server);
    let saved = serde_json::to_string(&p).unwrap();
    store.set_setting("proxy", Some(&saved)).unwrap();
    secrets.set("proxy", p.login().as_deref()).unwrap();
    assert!(!saved.contains("me@work") && !saved.contains("p:1"));

    let mut again: Proxy = serde_json::from_str(&saved).unwrap();
    again.set_login(secrets.get("proxy").unwrap().as_deref());
    assert!(again == p);
    secrets.set("proxy", None).unwrap();
    assert_eq!(secrets.get("proxy").unwrap(), None);
}

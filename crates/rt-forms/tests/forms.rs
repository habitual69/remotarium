use rt_forms::{FieldKind, Form, Part, Values, parts_of, write_parts};
use rt_rc::types::Provider;

fn providers() -> Vec<Provider> {
    let mut v: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/providers.json")).unwrap();
    serde_json::from_value(v["providers"].take()).unwrap()
}

fn form(name: &str) -> Form {
    Form::from_provider(providers().iter().find(|p| p.name == name).unwrap())
}

fn names(f: &Form, v: &Values) -> Vec<String> {
    let all = f.visible_fields(v, false);
    all.map(|f| f.option.name.clone()).collect()
}

fn values(pairs: &[(&str, &str)]) -> Values {
    let own = |(k, v): &(&str, &str)| (k.to_string(), v.to_string());
    pairs.iter().map(own).collect()
}

#[test]
fn every_provider_builds_a_form_whose_defaults_are_valid() {
    let all = providers();
    assert_eq!(all.len(), 69);
    for p in &all {
        let f = Form::from_provider(p);
        for (name, problem) in f.validate(&Values::new()) {
            // Without input, the only complaint may be a missing required value.
            assert!(
                problem.starts_with("Enter the"),
                "{} {name}: {problem}",
                p.name
            );
        }
    }
}

#[test]
fn s3_fields_follow_provider() {
    let f = form("s3");
    let aws = values(&[("provider", "AWS")]);
    let minio = values(&[("provider", "Minio")]);
    assert_ne!(names(&f, &aws), names(&f, &minio));
    let region = |v: &Values| {
        let fields: Vec<_> = f.visible_fields(v, false).collect();
        let r = fields.iter().find(|f| f.option.name == "region").unwrap();
        r.choices(v).iter().any(|e| e.value == "us-east-2")
    };
    assert!(region(&aws) && !region(&minio));
}

#[test]
fn values_for_another_provider_are_not_sent() {
    let f = form("s3");
    let hidden = f
        .visible_fields(&values(&[("provider", "AWS")]), false)
        .map(|f| f.option.name.clone())
        .collect::<Vec<_>>();
    let minio = values(&[("provider", "Minio")]);
    let other = hidden
        .iter()
        .find(|n| !names(&f, &minio).contains(n))
        .unwrap();
    let v = values(&[("provider", "Minio"), (other, "x"), ("endpoint", "")]);
    assert_eq!(f.submit(&v), minio);
}

#[test]
fn password_fields_are_masked() {
    for (kind, option, want) in [
        ("crypt", "password", FieldKind::Password),
        ("sftp", "pass", FieldKind::Password),
        ("s3", "secret_access_key", FieldKind::Secret),
        ("drive", "client_secret", FieldKind::Secret),
        ("sftp", "host", FieldKind::Text),
    ] {
        let f = form(kind);
        let field = f.fields.iter().find(|f| f.option.name == option).unwrap();
        assert_eq!(field.kind, want, "{kind} {option}");
    }
}

#[test]
fn remotes_built_on_others_ask_for_places() {
    for p in &providers() {
        for f in Form::from_provider(p).fields {
            let help = f.option.help.to_lowercase();
            // How rclone describes such an option, whatever its name is.
            let other = f.option.name == "remote" || help.contains("remote:path");
            let want = match (p.name.as_str(), other) {
                ("combine", true) => FieldKind::Places { named: true },
                ("union", _) if f.option.name == "upstreams" => FieldKind::Places { named: false },
                (_, true) => FieldKind::Place,
                (_, false) => continue,
            };
            assert_eq!(f.kind, want, "{} {}", p.name, f.option.name);
        }
    }
}

#[test]
fn places_are_checked() {
    let one = |kind: &str, name: &str, v: &str| {
        let f = form(kind);
        let field = f.fields.iter().find(|f| f.option.name == name).unwrap();
        field.problem(&values(&[(name, v)])).unwrap_or_default()
    };
    for good in ["gdrive:", "gdrive:a b", "/srv", "D:\\a", ":s3,env_auth:b"] {
        assert_eq!(one("crypt", "remote", good), "", "{good}");
    }
    // rclone would make a folder of this name next to itself.
    assert!(one("crypt", "remote", "gdrive").contains("“gdrive:”"));
    assert!(one("union", "upstreams", "a: gdrive").contains("“gdrive:”"));
    assert!(one("union", "upstreams", "").starts_with("Enter the"));
    assert_eq!(one("combine", "upstreams", "a=x: b=x:"), "");
    assert!(one("combine", "upstreams", "a=x: a=y:").contains("two folders"));
    assert!(one("combine", "upstreams", "a=").contains("for “a”"));
}

#[test]
fn several_places_are_read_and_written() {
    let part = |name: &str, place: &str, mode: &str| Part {
        name: name.into(),
        place: place.into(),
        mode: mode.into(),
    };
    for (named, text, parts) in [
        (false, "", vec![]),
        (
            false,
            "a: b:c",
            vec![part("", "a:", ""), part("", "b:c", "")],
        ),
        (
            false,
            r#""a:b c:ro" D:\x:nc b::writeback"#,
            vec![
                part("", "a:b c", "ro"),
                part("", "D:\\x", "nc"),
                part("", "b:", "writeback"),
            ],
        ),
        (false, "a:ro", vec![part("", "a:ro", "")]),
        (
            true,
            r#""my x=a:b c" y=b,z=true:"#,
            vec![part("my x", "a:b c", ""), part("y", "b,z=true:", "")],
        ),
        (
            false,
            r#""a,url=""http://b"":c""#,
            vec![part("", r#"a,url="http://b":c"#, "")],
        ),
    ] {
        assert_eq!(parts_of(text, named), parts, "{text}");
        assert_eq!(write_parts(&parts, named), text);
    }
    // More room than needed, and a name that was left out.
    assert_eq!(parts_of(" a:   b: ", false).len(), 2);
    let all = [
        part("", "gdrive:", ""),
        part("", "a:Photos/2026/", ""),
        part("", "", ""),
    ];
    assert_eq!(
        write_parts(&all, true),
        "gdrive=gdrive: 2026=a:Photos/2026/"
    );
}

#[test]
fn wrong_input_is_explained() {
    let f = form("sftp");
    let v = values(&[
        ("host", "h"),
        ("port", "abc"),
        ("idle_timeout", "soon"),
        ("chunk_size", "big"),
    ]);
    let got: Vec<_> = f.validate(&v).into_iter().map(|(n, _)| n).collect();
    assert_eq!(got, ["port", "idle_timeout", "chunk_size"]);
    let v = values(&[
        ("host", "h"),
        ("port", "22"),
        ("idle_timeout", "1m30s"),
        ("chunk_size", "64Ki"),
    ]);
    assert!(f.validate(&v).is_empty());
}

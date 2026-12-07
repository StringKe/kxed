use super::{default_port_for_scheme, UrlBuilder, UrlError};
use proptest::prelude::*;

#[test]
fn parses_and_builds_all_supported_protocols() {
    let cases = [
        ("http://example.com:80/a", "http://example.com/a", Some(80)),
        (
            "https://Example.COM:443/v1",
            "https://example.com/v1",
            Some(443),
        ),
        (
            "ws://ws.example.com:80/stream",
            "ws://ws.example.com/stream",
            Some(80),
        ),
        (
            "wss://ws.example.com:443/stream",
            "wss://ws.example.com/stream",
            Some(443),
        ),
        (
            "ftp://user:pass@ftp.example.com:21/pub/a.zip",
            "ftp://user:pass@ftp.example.com/pub/a.zip",
            Some(21),
        ),
        (
            "ftps://ftp.example.com:990/dir",
            "ftps://ftp.example.com/dir",
            Some(990),
        ),
        (
            "sftp://ops@bastion.example.com:22/var/log",
            "sftp://ops@bastion.example.com/var/log",
            Some(22),
        ),
        (
            "ssh://git@github.com:22/org/repo",
            "ssh://git@github.com/org/repo",
            Some(22),
        ),
        (
            "redis://:s3cr3t@127.0.0.1:6379/0",
            "redis://:s3cr3t@127.0.0.1/0",
            Some(6379),
        ),
        (
            "rediss://cache.internal:6379/1",
            "rediss://cache.internal/1",
            Some(6379),
        ),
        (
            "postgres://app:pwd@db.local:5432/prod?sslmode=require",
            "postgres://app:pwd@db.local/prod?sslmode=require",
            Some(5432),
        ),
        (
            "mysql://root:pwd@127.0.0.1:3306/app",
            "mysql://root:pwd@127.0.0.1/app",
            Some(3306),
        ),
        ("file:///etc/hosts", "file:///etc/hosts", None),
        (
            "kxed+mesh://node-1.internal:9443/sync",
            "kxed+mesh://node-1.internal:9443/sync",
            Some(9443),
        ),
        ("mailto:ops@example.com", "mailto:ops@example.com", None),
    ];
    for (raw, expected, effective_port) in cases {
        let parsed = UrlBuilder::parse(raw).unwrap_or_else(|e| panic!("{raw}: {e}"));
        assert_eq!(parsed.build(), expected, "raw={raw}");
        assert_eq!(parsed.effective_port(), effective_port, "raw={raw}");
        assert_eq!(parsed.to_string(), expected);
    }
    assert_eq!(default_port_for_scheme("HTTPS"), Some(443));
    assert_eq!(default_port_for_scheme("postgresql"), Some(5432));
    assert_eq!(default_port_for_scheme("custom"), None);
}

#[test]
fn handles_relative_protocol_relative_and_ipv6() {
    let rel = UrlBuilder::parse("/api/v1/items?tag=a&tag=b#top").unwrap();
    assert!(rel.is_relative());
    assert!(!rel.is_http_or_https());
    assert_eq!(rel.path_str(), "/api/v1/items");
    assert_eq!(rel.query_params("tag"), vec!["a", "b"]);
    assert_eq!(rel.hash_str(), Some("top"));
    assert_eq!(rel.origin(), None);
    assert_eq!(rel.build(), "/api/v1/items?tag=a&tag=b#top");

    let proto_rel = UrlBuilder::parse("//CDN.Example.com:8443/app.js").unwrap();
    assert!(proto_rel.is_relative());
    assert_eq!(proto_rel.host_str(), Some("cdn.example.com"));
    assert_eq!(proto_rel.port_number(), Some(8443));
    assert_eq!(proto_rel.build(), "//cdn.example.com:8443/app.js");

    let v6 = UrlBuilder::parse("https://[2001:DB8::1]:8080/health").unwrap();
    assert!(v6.is_http_or_https());
    assert_eq!(v6.host_str(), Some("[2001:db8::1]"));
    assert_eq!(v6.port_number(), Some(8080));
    assert_eq!(v6.origin().as_deref(), Some("https://[2001:db8::1]:8080"));
    assert_eq!(v6.build(), "https://[2001:db8::1]:8080/health");

    let built_v6 = UrlBuilder::new()
        .scheme("https")
        .host("::1")
        .port(443)
        .path("/ok")
        .build();
    assert_eq!(built_v6, "https://[::1]/ok");
}

#[test]
fn redacts_password_in_debug_and_redacted_string() {
    let url = UrlBuilder::parse("postgres://admin:TopSecret99!@db.example.com:5432/app").unwrap();
    assert!(url.has_credentials());
    assert_eq!(url.username_str(), Some("admin"));
    assert_eq!(url.password_str(), Some("TopSecret99!"));

    let debug_str = format!("{url:?}");
    assert!(
        !debug_str.contains("TopSecret99!"),
        "debug leaked password: {debug_str}"
    );
    assert!(debug_str.contains("[REDACTED]"));

    let redacted = url.to_redacted_string();
    assert_eq!(redacted, "postgres://admin:[REDACTED]@db.example.com/app");
    assert!(!redacted.contains("TopSecret99!"));

    let redis = UrlBuilder::parse("redis://:onlypass@127.0.0.1:6379/2").unwrap();
    assert_eq!(redis.username_str(), None);
    assert_eq!(redis.password_str(), Some("onlypass"));
    assert_eq!(
        redis.to_redacted_string(),
        "redis://:[REDACTED]@127.0.0.1/2"
    );

    let cleared = url.clear_credentials();
    assert!(!cleared.has_credentials());
    assert_eq!(cleared.build(), "postgres://db.example.com/app");
}

#[test]
fn chained_path_query_hash_origin_and_template_expansion() {
    let url = UrlBuilder::new()
        .scheme("HTTPS")
        .domain("API.Example.com.")
        .port(8443)
        .path("/v1/")
        .join_path("/users//profile/")
        .push_segment("a/b?c#d")
        .query("q", "中文 空格+&=100%")
        .query("tag", "rust")
        .query("tag", "kxed")
        .set_query("tag", "utils")
        .hash("#section-1");

    assert_eq!(url.query_param("q"), Some("中文 空格+&=100%"));
    assert_eq!(url.query_params("tag"), vec!["utils"]);
    assert_eq!(url.hash_str(), Some("section-1"));
    let built = url.build();
    let reparsed: UrlBuilder = built.parse().unwrap();
    assert_eq!(reparsed.query_param("q"), Some("中文 空格+&=100%"));
    assert_eq!(reparsed.path_str(), "/v1/users//profile/a%2Fb%3Fc%23d");
    assert_eq!(
        reparsed.normalize_path().path_str(),
        "/v1/users/profile/a%2Fb%3Fc%23d"
    );

    let dot_norm = UrlBuilder::parse("https://example.com/a/b/../c/./d//e/")
        .unwrap()
        .normalize_path();
    assert_eq!(dot_norm.path_str(), "/a/c/d/e/");

    let a = UrlBuilder::parse("https://example.com:443/a").unwrap();
    let b = UrlBuilder::parse("https://example.com/b").unwrap();
    let c = UrlBuilder::parse("http://example.com/b").unwrap();
    assert!(a.is_same_origin_as(&b));
    assert!(!a.is_same_origin_as(&c));

    let tpl = UrlBuilder::parse("{scheme}://{host}/auth/callback?next=/home").unwrap();
    let expanded = tpl.expand_template("https", "app.example.com:8443");
    assert_eq!(
        expanded.build(),
        "https://app.example.com:8443/auth/callback?next=%2Fhome"
    );
    let expanded_default = tpl.expand_template("https", "app.example.com:443");
    assert_eq!(
        expanded_default.build(),
        "https://app.example.com/auth/callback?next=%2Fhome"
    );

    let trimmed = url
        .remove_query("q")
        .clear_query()
        .clear_hash()
        .clear_port();
    assert_eq!(trimmed.query_param("q"), None);
    assert_eq!(trimmed.hash_str(), None);
    assert_eq!(trimmed.port_number(), None);
}

#[test]
fn rejects_crlf_control_chars_and_invalid_inputs() {
    assert_eq!(UrlBuilder::parse(""), Err(UrlError::EmptyInput));
    assert_eq!(UrlBuilder::parse("   "), Err(UrlError::EmptyInput));
    assert_eq!(
        UrlBuilder::parse("https://example.com/a\r\nSet-Cookie: x=1"),
        Err(UrlError::ControlChar)
    );
    assert_eq!(
        UrlBuilder::parse("https://example.com/a\0b"),
        Err(UrlError::ControlChar)
    );
    assert_eq!(
        UrlBuilder::parse("\nhttps://example.com/a"),
        Err(UrlError::ControlChar)
    );
    assert!(matches!(
        UrlBuilder::parse("123://example.com"),
        Err(UrlError::InvalidScheme(_))
    ));
    assert!(matches!(
        UrlBuilder::parse("://example.com"),
        Err(UrlError::InvalidScheme(_))
    ));
    assert!(matches!(
        UrlBuilder::parse("https://example.com:99999/a"),
        Err(UrlError::InvalidPort(_))
    ));
    assert!(matches!(
        UrlBuilder::parse("https://example.com:/a"),
        Err(UrlError::InvalidPort(_))
    ));
    assert_eq!(
        UrlBuilder::parse("https:///no-host"),
        Err(UrlError::MissingHost)
    );
    assert!(matches!(
        UrlBuilder::parse("https://example.com/?k=%ZZ"),
        Err(UrlError::InvalidEncoding(_))
    ));
    assert!(matches!(
        UrlBuilder::parse("https://example.com/?k=%FF"),
        Err(UrlError::InvalidEncoding(_))
    ));
}

#[test]
fn serde_round_trip_and_deserialization_guard() {
    let url = UrlBuilder::parse("https://example.com/api?k=v#h").unwrap();
    let json = serde_json::to_string(&url).unwrap();
    assert_eq!(json, "\"https://example.com/api?k=v#h\"");
    let decoded: UrlBuilder = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, url);

    let bad = serde_json::from_str::<UrlBuilder>("\"https://example.com/a\\r\\nX: 1\"");
    assert!(bad.is_err());
}

proptest! {
    #[test]
    fn prop_full_protocol_query_and_segment_round_trip(
        scheme in prop_oneof![
            Just("http"), Just("https"), Just("ws"), Just("wss"),
            Just("ftp"), Just("ftps"), Just("sftp"), Just("redis"),
            Just("postgres"), Just("mysql"),
        ],
        host in "[a-z][a-z0-9-]{0,12}(\\.[a-z][a-z0-9-]{0,8}){0,2}",
        port in prop::option::of(1u16..=65535),
        seg in "[^\x00-\x1f\x7f]{1,16}",
        qkey in "[^\x00-\x1f\x7f]{1,12}",
        qval in "[^\x00-\x1f\x7f]{0,20}",
        frag in prop::option::of("[^\x00-\x1f\x7f#]{1,12}"),
    ) {
        let mut builder = UrlBuilder::new()
            .scheme(scheme)
            .host(&host)
            .push_segment(&seg)
            .query(&qkey, &qval);
        if let Some(p) = port {
            builder = builder.port(p);
        }
        if let Some(ref f) = frag {
            builder = builder.fragment(f);
        }
        let built = builder.build();
        let reparsed = UrlBuilder::parse(&built).expect("built url must parse cleanly");
        prop_assert_eq!(reparsed.build(), built);
        prop_assert_eq!(reparsed.scheme_str(), Some(scheme));
        prop_assert_eq!(reparsed.host_str(), Some(host.as_str()));
        prop_assert_eq!(reparsed.query_param(&qkey), Some(qval.as_str()));
        prop_assert_eq!(reparsed.hash_str(), frag.as_deref());
    }

    #[test]
    fn prop_control_chars_always_rejected(
        prefix in "[a-zA-Z0-9:/._-]{0,20}",
        ctrl in prop_oneof![Just('\r'), Just('\n'), Just('\0'), Just('\t')],
        suffix in "[a-zA-Z0-9:/._-]{0,20}",
    ) {
        let raw = format!("https://example.com/{prefix}{ctrl}{suffix}");
        prop_assert_eq!(UrlBuilder::parse(&raw), Err(UrlError::ControlChar));
    }

    #[test]
    fn prop_password_never_leaks_in_debug_or_redacted(
        user in "[a-zA-Z0-9_-]{1,10}",
        pass in "[a-zA-Z0-9!#$*+=_-]{6,16}",
    ) {
        let url = UrlBuilder::new()
            .scheme("postgres")
            .username(&user)
            .password(&pass)
            .host("db.internal")
            .path("/main");
        let debug = format!("{url:?}");
        let redacted = url.to_redacted_string();
        prop_assert!(!debug.contains(&pass));
        prop_assert!(!redacted.contains(&pass));
        prop_assert!(redacted.contains("[REDACTED]"));
    }
}

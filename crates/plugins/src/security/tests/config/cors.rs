use super::assert_rejected;
use crate::security::tests::support::repository;
use crate::security::SecurityConfig;
use serde_json::json;

#[test]
fn wildcard_with_credentials_is_rejected() {
    let repository = repository(&[
        ("security.cors.allow_origins", json!(["*"])),
        ("security.cors.allow_credentials", json!(true)),
    ]);
    assert_rejected(repository, "wildcard origin");
}

#[test]
fn malformed_origins_and_headers_are_rejected() {
    let origin = repository(&[(
        "security.cors.allow_origins",
        json!(["https://example.com/private"]),
    )]);
    assert_rejected(origin, "without path");

    let header = repository(&[(
        "security.headers.content_security_policy",
        json!("default-src 'none'\r\nx-injected: yes"),
    )]);
    assert_rejected(header, "bounded HTTP header");

    let oversized_origin = format!("https://{}.example", "a".repeat(2_049));
    let origin = repository(&[("security.cors.allow_origins", json!([oversized_origin]))]);
    assert_rejected(origin, "2048 bytes");

    let header = repository(&[(
        "security.headers.content_security_policy",
        json!("a".repeat(8_193)),
    )]);
    assert_rejected(header, "bounded HTTP header");
}

#[test]
fn origins_must_equal_the_browser_serialization() {
    for origin in [
        "https://client.example/",
        "https://client.example#fragment",
        "https://client.example:443",
        "http://client.example:80",
        "https://client.example:",
        "https://Client.Example",
        "HTTPS://client.example",
        "https://user@client.example",
    ] {
        let repository = repository(&[("security.cors.allow_origins", json!([origin]))]);
        assert_rejected(repository, "serialized");
    }
    let accepted = repository(&[(
        "security.cors.allow_origins",
        json!([
            "https://client.example:8443",
            "http://127.0.0.1:3000",
            "http://[::1]:8080"
        ]),
    )]);
    assert_eq!(
        accepted
            .config::<SecurityConfig>()
            .unwrap()
            .cors
            .allow_origins
            .len(),
        3
    );
}

#[test]
fn origin_errors_name_the_whatwg_serialization() {
    for (origin, expected) in [
        ("http://127.1", "`http://127.0.0.1`"),
        ("http://0x7f.0.0.1:3000", "`http://127.0.0.1:3000`"),
        ("http://[0:0:0:0:0:0:0:1]:8080", "`http://[::1]:8080`"),
        ("http://[::FFFF:127.0.0.1]", "`http://[::ffff:7f00:1]`"),
        ("https://ex%61mple.com", "`https://example.com`"),
        ("https://bücher.example", "`https://xn--bcher-kva.example`"),
        ("https://Client.Example:443", "`https://client.example`"),
    ] {
        let repository = repository(&[("security.cors.allow_origins", json!([origin]))]);
        assert_rejected(repository, expected);
    }
    for origin in ["ftp://client.example", "file:///tmp", "not an origin"] {
        let repository = repository(&[("security.cors.allow_origins", json!([origin]))]);
        assert_rejected(repository, "cors.allow_origins");
    }
}

#[test]
fn contradictory_cors_and_header_policies_are_rejected() {
    for (path, value, expected) in [
        (
            "security.cors.allow_origins",
            json!(["*", "https://client.example"]),
            "explicit origins",
        ),
        (
            "security.cors.allow_origins",
            json!(["https://client.example", "https://client.example"]),
            "duplicate",
        ),
        (
            "security.headers.hsts",
            json!("includeSubDomains"),
            "max-age",
        ),
        ("security.headers.hsts", json!("max-age=0"), "max-age"),
        (
            "security.headers.x_content_type_options",
            json!("sniff"),
            "nosniff",
        ),
        (
            "security.headers.referrer_policy",
            json!("always"),
            "referrer_policy",
        ),
    ] {
        assert_rejected(repository(&[(path, value)]), expected);
    }
}

#[test]
fn websocket_origin_exempt_paths_validation_enforces_canonical_non_root_unique_entries() {
    let accepted = repository(&[(
        "security.cors.websocket_origin_exempt_paths",
        json!(["/_mesh/v1", "/s2s/ws"]),
    )]);
    assert_eq!(
        accepted
            .config::<SecurityConfig>()
            .unwrap()
            .cors
            .websocket_origin_exempt_paths,
        vec!["/_mesh/v1", "/s2s/ws"]
    );

    for bad in [
        "/",
        "",
        "_mesh/v1",
        "/_mesh/v1/",
        "/_mesh/v1/../ws",
        "/_mesh/./v1",
        "/_mesh//v1",
        "/%5fmesh/v1",
        "/_mesh%2fv1",
        "/_mesh/v1?x=1",
        "/_mesh/v1#frag",
    ] {
        assert_rejected(
            repository(&[("security.cors.websocket_origin_exempt_paths", json!([bad]))]),
            "websocket_origin_exempt_paths",
        );
    }

    assert_rejected(
        repository(&[(
            "security.cors.websocket_origin_exempt_paths",
            json!(["/_mesh/v1", "/_mesh/v1"]),
        )]),
        "duplicate",
    );

    let too_many: Vec<String> = (0..65).map(|i| format!("/s2s/ws-{i}")).collect();
    assert_rejected(
        repository(&[(
            "security.cors.websocket_origin_exempt_paths",
            json!(too_many),
        )]),
        "at most 64",
    );
}

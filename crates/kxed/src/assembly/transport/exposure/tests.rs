use super::*;

fn policy(http: &str, management: bool, security: bool, allow: bool) -> ExposurePolicy {
    ExposurePolicy {
        http: Some(http.parse().unwrap()),
        websocket: None,
        management: management.then(|| "10.0.0.5:9090".parse().unwrap()),
        security_registered: security,
        allow_without_security: allow,
        public_enabled: true,
        trusted_proxy_unset: false,
        implicit_environment: None,
        release_build: false,
    }
}

#[test]
fn a_public_bind_on_an_implicit_environment_overlay_is_rejected() {
    for release_build in [false, true] {
        let mut implicit = policy("0.0.0.0:8080", true, true, false);
        implicit.implicit_environment = Some("local".to_owned());
        implicit.release_build = release_build;
        let error = rejection(&implicit).unwrap();
        for expected in ["KXED_ENV is unset", "\"local\"", "production"] {
            assert!(error.contains(expected), "{error}");
        }
        let mut background = policy("0.0.0.0:8080", false, false, false);
        background.public_enabled = false;
        background.implicit_environment = Some("local".to_owned());
        background.release_build = release_build;
        assert_eq!(rejection(&background), None);
    }
}

/// 应用绑回环、同机反向代理对外时业务端口不离开回环：release 构建照样拒绝隐式 overlay，`cargo run` 的 debug 构建放行。
#[test]
fn a_release_build_rejects_an_implicit_environment_overlay_on_loopback() {
    let mut loopback = policy("127.0.0.1:8080", false, true, false);
    loopback.implicit_environment = Some("local".to_owned());
    assert_eq!(rejection(&loopback), None);
    loopback.release_build = true;
    let error = rejection(&loopback).unwrap();
    for expected in [
        "release build",
        "KXED_ENV is unset",
        "\"local\"",
        "production",
    ] {
        assert!(error.contains(expected), "{error}");
    }
    loopback.implicit_environment = None;
    assert_eq!(rejection(&loopback), None);
}

#[test]
fn a_public_bind_with_an_unset_trusted_proxy_policy_is_rejected() {
    let mut unset = policy("0.0.0.0:8080", true, true, false);
    unset.trusted_proxy_unset = true;
    let error = rejection(&unset).unwrap();
    for expected in [
        "security.trusted_proxy.policy",
        "\"peer\"",
        "\"forwarded_headers\"",
    ] {
        assert!(error.contains(expected), "{error}");
    }
    let mut loopback = policy("127.0.0.1:8080", false, true, false);
    loopback.trusted_proxy_unset = true;
    assert_eq!(rejection(&loopback), None);
    unset.trusted_proxy_unset = false;
    assert_eq!(rejection(&unset), None);
}

fn rejection(policy: &ExposurePolicy) -> Option<String> {
    check_exposure(policy).err().map(|error| error.to_string())
}

#[test]
fn loopback_binds_need_neither_security_nor_management() {
    assert_eq!(
        rejection(&policy("127.0.0.1:8080", false, false, false)),
        None
    );
    assert_eq!(rejection(&policy("[::1]:8080", false, false, false)), None);
}

#[test]
fn a_public_bind_without_security_is_rejected_unless_acknowledged() {
    for bind in ["0.0.0.0:8080", "[::]:8080", "10.0.0.5:8080"] {
        let error = rejection(&policy(bind, true, false, false)).unwrap();
        assert!(error.contains("allow_without_security"), "{error}");
        assert_eq!(rejection(&policy(bind, true, false, true)), None);
    }
}

#[test]
fn a_v4_mapped_loopback_bind_counts_as_loopback() {
    assert_eq!(
        rejection(&policy("[::ffff:127.0.0.1]:8080", false, false, false)),
        None
    );
}

#[test]
fn only_a_public_management_address_is_flagged() {
    let mut exposed = policy("127.0.0.1:8080", false, false, false);
    for bind in ["203.0.113.7:9090", "[2001:db8::7]:9090"] {
        exposed.management = Some(bind.parse().unwrap());
        assert_eq!(public_management(&exposed), exposed.management, "{bind}");
    }
    for bind in [
        "0.0.0.0:9090",
        "[::]:9090",
        "127.0.0.1:9090",
        "10.0.0.5:9090",
        "[fd00::8]:9090",
    ] {
        exposed.management = Some(bind.parse().unwrap());
        assert_eq!(public_management(&exposed), None, "{bind}");
    }
    exposed.management = None;
    assert_eq!(public_management(&exposed), None);
}

#[test]
fn the_acknowledgement_does_not_waive_the_management_listener() {
    let error = rejection(&policy("0.0.0.0:8080", false, false, true)).unwrap();
    assert!(
        error.contains("server.management.bind is required"),
        "{error}"
    );
    let error = rejection(&policy("0.0.0.0:8080", false, true, false)).unwrap();
    assert!(
        error.contains("server.management.bind is required"),
        "{error}"
    );
    assert_eq!(rejection(&policy("0.0.0.0:8080", true, true, false)), None);
}

#[test]
fn a_public_websocket_listener_counts_as_exposure() {
    let mut exposed = policy("127.0.0.1:8080", false, false, false);
    exposed.websocket = Some("0.0.0.0:8081".parse().unwrap());
    let error = rejection(&exposed).unwrap();
    assert!(
        error.starts_with("server.websocket.bind 0.0.0.0:8081 is reachable beyond loopback"),
        "{error}"
    );
    assert!(!error.contains("server.http.bind"), "{error}");
    exposed.allow_without_security = true;
    let error = rejection(&exposed).unwrap();
    assert!(
        error.contains("required when server.websocket.bind is not loopback"),
        "{error}"
    );
    exposed.management = Some("10.0.0.5:9090".parse().unwrap());
    assert_eq!(
        exposure_notice(&exposed),
        Some(ExposureNotice::Acknowledged(Listener::websocket(
            "0.0.0.0:8081".parse().unwrap()
        )))
    );
    exposed.security_registered = true;
    exposed.trusted_proxy_unset = true;
    let error = rejection(&exposed).unwrap();
    assert!(
        error.starts_with("server.websocket.bind 0.0.0.0:8081 is reachable beyond loopback while security.trusted_proxy.policy is unset"),
        "{error}"
    );
}

#[test]
fn a_public_http_listener_is_reported_under_its_own_key() {
    let error = rejection(&policy("0.0.0.0:8080", false, false, false)).unwrap();
    assert!(
        error.starts_with("server.http.bind 0.0.0.0:8080 is reachable beyond loopback"),
        "{error}"
    );
    let error = rejection(&policy("0.0.0.0:8080", false, false, true)).unwrap();
    assert!(
        error.contains("required when server.http.bind is not loopback"),
        "{error}"
    );
}

#[test]
fn listeners_are_classified_for_the_startup_notice() {
    let loopback = policy("127.0.0.1:8080", false, false, false);
    assert_eq!(
        exposure_notice(&loopback),
        Some(ExposureNotice::Loopback(Listener::http(
            "127.0.0.1:8080".parse().unwrap()
        )))
    );
    let acknowledged = policy("0.0.0.0:8080", true, false, true);
    assert_eq!(
        exposure_notice(&acknowledged),
        Some(ExposureNotice::Acknowledged(Listener::http(
            "0.0.0.0:8080".parse().unwrap()
        )))
    );
    assert_eq!(
        exposure_notice(&policy("127.0.0.1:8080", false, true, false)),
        None
    );
    let mut background = loopback;
    background.public_enabled = false;
    assert_eq!(exposure_notice(&background), None);
}

#[test]
fn a_loopback_bind_with_security_and_an_unset_trusted_proxy_policy_is_flagged() {
    let mut unset = policy("127.0.0.1:8080", false, true, false);
    unset.trusted_proxy_unset = true;
    assert_eq!(
        exposure_notice(&unset),
        Some(ExposureNotice::TrustedProxyUnset(Listener::http(
            "127.0.0.1:8080".parse().unwrap()
        )))
    );
    let mut public = policy("0.0.0.0:8080", true, true, false);
    public.trusted_proxy_unset = true;
    assert_eq!(exposure_notice(&public), None);
    unset.public_enabled = false;
    assert_eq!(exposure_notice(&unset), None);
}

#[test]
fn every_missing_exposure_item_is_reported_in_one_error() {
    let error = rejection(&policy("0.0.0.0:8080", false, false, false)).unwrap();
    assert!(error.contains("without SecurityPlugin"), "{error}");
    assert!(
        error.contains("server.management.bind is required"),
        "{error}"
    );
    let mut unset = policy("0.0.0.0:8080", false, true, false);
    unset.trusted_proxy_unset = true;
    let error = rejection(&unset).unwrap();
    assert!(
        error.contains("server.management.bind is required"),
        "{error}"
    );
    assert!(
        error.contains("security.trusted_proxy.policy is unset"),
        "{error}"
    );
}

#[test]
fn processes_without_public_connections_are_exempt_but_warned_on_wildcard_or_public_binds() {
    for bind in ["0.0.0.0:8080", "[::]:8080", "203.0.113.7:8080"] {
        let mut background = policy(bind, false, false, false);
        background.public_enabled = false;
        background.websocket = Some("127.0.0.1:8081".parse().unwrap());
        assert_eq!(rejection(&background), None);
        let expected = ExposureNotice::Background(Listener::http(bind.parse().unwrap()));
        assert_eq!(exposure_notice(&background), Some(expected));
    }
    for bind in ["10.0.1.8:8080", "192.168.1.2:8080", "[fd00::8]:8080"] {
        let mut background = policy(bind, false, false, false);
        background.public_enabled = false;
        background.websocket = Some("0.0.0.0:8081".parse().unwrap());
        assert_eq!(exposure_notice(&background), None, "{bind}");
    }
}

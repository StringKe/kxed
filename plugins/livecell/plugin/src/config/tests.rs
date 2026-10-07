//! `livecell.*` 的配置合同：默认值、source precedence、fail-closed 与错误脱敏。

use super::{LivecellSection, SwitchMode};
use kxed_core::{ConfigError, ConfigLoader};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

fn section(
    defaults: &[(&str, serde_json::Value)],
    overrides: &[(&str, serde_json::Value)],
) -> Result<Arc<LivecellSection>, ConfigError> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in defaults {
        loader = loader.with_default(path, value.clone()).expect("default");
    }
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).expect("override");
    }
    loader
        .load()
        .expect("config load")
        .section::<LivecellSection>()
}

#[test]
fn asset_delivery_is_unset_until_it_is_configured() {
    let section = section(&[], &[]).expect("section");
    let assets = section.assets();
    assert_eq!(assets.local_dir(), None);
    assert_eq!(assets.publish_dir(), None);
    assert_eq!(assets.base_url(), None);
}

/// 三层来源：section defaults 最低，loader default 次之，override 最高。
#[test]
fn asset_settings_follow_source_precedence() {
    let section = section(
        &[
            ("livecell.assets.local_dir", json!("/srv/from-default")),
            ("livecell.assets.base_url", json!("/from-default")),
        ],
        &[("livecell.assets.base_url", json!("https://cdn.test/kxed"))],
    )
    .expect("section");

    let assets = section.assets();
    assert_eq!(assets.local_dir(), Some(Path::new("/srv/from-default")));
    assert_eq!(assets.base_url(), Some("https://cdn.test/kxed"));
    assert_eq!(assets.publish_dir(), None);
}

#[test]
fn asset_base_url_accepts_site_relative_and_https_prefixes() {
    for value in [
        "/static/livecell",
        "https://cdn.test/kxed",
        "http://assets.internal:8080/kxed/",
    ] {
        let section = section(&[], &[("livecell.assets.base_url", json!(value))])
            .unwrap_or_else(|error| panic!("{value} must be accepted: {error}"));
        assert_eq!(section.assets().base_url(), Some(value));
    }
}

/// 目录与前缀会出现在日志里，报错只说明规则，不回显运维配的取值。
#[test]
fn asset_errors_do_not_echo_the_configured_value() {
    let error = section(
        &[],
        &[("livecell.assets.base_url", json!("ftp://secret-host/path"))],
    )
    .expect_err("scheme must fail closed");
    let ConfigError::Section { message, .. } = &error else {
        panic!("expected section error, got {error:?}");
    };
    assert!(!message.contains("secret-host"), "{message}");
    assert!(message.contains("assets.base_url"), "{message}");
}

#[test]
fn misspelled_keys_are_rejected() {
    for (path, value) in [
        ("livecell.assets.base_uri", json!("/static")),
        ("livecell.recovery.max_store_byte", json!(4096)),
        ("livecell.session_cookie.secured", json!(false)),
    ] {
        let error = section(&[], &[(path, value)]).expect_err("unknown field must fail closed");
        assert!(
            matches!(&error, ConfigError::Section { namespace, .. } if *namespace == "livecell"),
            "{path}: {error:?}"
        );
    }
}

/// 环境变量以文本到达：开关接受 `true`/`false` 文本，`recovery` 表内的大小接受数字文本。
#[test]
fn switches_and_sizes_accept_their_environment_text() {
    let detailed = section(
        &[],
        &[
            ("livecell.recovery.mode", json!("false")),
            ("livecell.recovery.max_store_bytes", json!("1048576")),
            ("livecell.forward.enabled", json!("true")),
        ],
    )
    .expect("section");
    assert_eq!(detailed.recovery().mode, SwitchMode::Off);
    assert_eq!(detailed.recovery().max_store_bytes, 1_048_576);
    assert_eq!(detailed.forward().enabled, SwitchMode::On);

    let scalar = section(&[], &[("livecell.recovery", json!("true"))]).expect("section");
    assert_eq!(scalar.recovery().mode, SwitchMode::On);
}

#[test]
fn the_page_policy_defaults_to_the_required_csp_and_rejects_bad_header_values() {
    let defaults = section(&[], &[]).expect("section");
    assert_eq!(
        defaults.content_security_policy(),
        kxed_livecell::REQUIRED_CSP
    );
    let configured = section(
        &[(
            "livecell.content_security_policy",
            json!("default-src 'self'"),
        )],
        &[(
            "livecell.content_security_policy",
            json!("default-src 'none'"),
        )],
    )
    .expect("section");
    assert_eq!(configured.content_security_policy(), "default-src 'none'");
    for invalid in ["", "   ", "default-src 'self'\r\nx-injected: 1"] {
        let error = section(&[], &[("livecell.content_security_policy", json!(invalid))])
            .expect_err("an unusable header value fails closed");
        assert!(!error.to_string().contains("x-injected"), "{error}");
    }
}

#[test]
fn trusted_proxy_defaults_to_inherit_and_accepts_three_modes() {
    use super::TrustedProxyMode;
    let defaults = section(&[], &[]).expect("section");
    assert_eq!(defaults.forward().trusted_proxy, TrustedProxyMode::Inherit);
    for (value, mode) in [
        ("inherit", TrustedProxyMode::Inherit),
        ("peer", TrustedProxyMode::Peer),
        ("forwarded_headers", TrustedProxyMode::ForwardedHeaders),
    ] {
        let section =
            section(&[], &[("livecell.forward.trusted_proxy", json!(value))]).expect("section");
        assert_eq!(section.forward().trusted_proxy, mode, "{value}");
    }
    assert!(section(
        &[],
        &[("livecell.forward.trusted_proxy", json!("disabled"))]
    )
    .is_err());
    assert!(TrustedProxyMode::Inherit.trusts_forwarded(Some(true)));
    assert!(!TrustedProxyMode::Inherit.trusts_forwarded(Some(false)));
    assert!(!TrustedProxyMode::Inherit.trusts_forwarded(None));
    assert!(!TrustedProxyMode::Peer.trusts_forwarded(Some(true)));
    assert!(TrustedProxyMode::ForwardedHeaders.trusts_forwarded(None));
}

#[test]
fn session_cookie_is_secure_unless_a_higher_source_turns_it_off() {
    assert!(section(&[], &[]).expect("section").session_cookie().secure);
    let overridden = section(
        &[("livecell.session_cookie.secure", json!(false))],
        &[("livecell.session_cookie.secure", json!(true))],
    )
    .expect("section");
    assert!(overridden.session_cookie().secure);
    let plain = section(&[("livecell.session_cookie.secure", json!(false))], &[]).expect("section");
    assert!(!plain.session_cookie().secure);
}

#[test]
fn forward_fails_closed_only_when_forced_on_without_public_connections() {
    assert!(SwitchMode::Auto.forward_builds(true).expect("auto public"));
    assert!(!SwitchMode::Auto
        .forward_builds(false)
        .expect("auto background"));
    assert!(SwitchMode::On.forward_builds(true).expect("on public"));
    assert!(!SwitchMode::Off
        .forward_builds(false)
        .expect("off background"));
    let error = SwitchMode::On
        .forward_builds(false)
        .expect_err("forced forward without public connections")
        .to_string();
    assert!(error.contains("PUBLIC_CONNECTIONS"), "{error}");
    assert!(error.contains("livecell.forward.enabled"), "{error}");
}

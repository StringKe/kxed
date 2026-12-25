//! `livecell.*` 的配置合同：默认值、source precedence、fail-closed 与错误脱敏。

use super::{LivecellConfig, LivecellSwitchMode};
use kxed_core::{ConfigError, ConfigLoader};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

fn section(
    defaults: &[(&str, serde_json::Value)],
    overrides: &[(&str, serde_json::Value)],
) -> Result<Arc<LivecellConfig>, ConfigError> {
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
        .config::<LivecellConfig>()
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
        ("livecell.i18n.supported", json!(["en"])),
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
            ("livecell.recovery.enabled", json!("false")),
            ("livecell.recovery.max_store_bytes", json!("1048576")),
            ("livecell.forward.enabled", json!("true")),
        ],
    )
    .expect("section");
    assert_eq!(detailed.recovery().enabled, LivecellSwitchMode::Off);
    assert_eq!(detailed.recovery().max_store_bytes, 1_048_576);
    assert_eq!(detailed.forward().enabled, LivecellSwitchMode::On);

    let scalar = section(&[], &[("livecell.recovery", json!("true"))]).expect("section");
    assert_eq!(scalar.recovery().enabled, LivecellSwitchMode::On);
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
    assert!(
        LivecellSwitchMode::Auto
            .should_build_forward(true)
            .expect("auto public")
    );
    assert!(
        !LivecellSwitchMode::Auto
            .should_build_forward(false)
            .expect("auto background")
    );
    assert!(
        LivecellSwitchMode::On
            .should_build_forward(true)
            .expect("on public")
    );
    assert!(
        !LivecellSwitchMode::Off
            .should_build_forward(false)
            .expect("off background")
    );
    let error = LivecellSwitchMode::On
        .should_build_forward(false)
        .expect_err("forced forward without public connections")
        .to_string();
    assert!(error.contains("PUBLIC_CONNECTIONS"), "{error}");
    assert!(error.contains("livecell.forward.enabled"), "{error}");
}

#[test]
fn command_transport_defaults_to_http_and_accepts_websocket() {
    assert_eq!(
        section(&[], &[]).expect("defaults").command_transport(),
        kxed_livecell::CommandTransport::Http
    );
    assert_eq!(
        section(&[], &[("livecell.command_transport", json!("websocket"))])
            .expect("websocket")
            .command_transport(),
        kxed_livecell::CommandTransport::Websocket
    );
    assert!(section(&[], &[("livecell.command_transport", json!("invalid"))]).is_err());
}

#[test]
fn push_transport_defaults_to_sse_and_rejects_unknown_values() {
    assert_eq!(
        section(&[], &[]).expect("defaults").push_transport(),
        kxed_livecell::PushTransport::Sse
    );
    for (raw, expected) in [
        ("sse", kxed_livecell::PushTransport::Sse),
        ("websocket", kxed_livecell::PushTransport::Websocket),
        ("webtransport", kxed_livecell::PushTransport::WebTransport),
        ("none", kxed_livecell::PushTransport::None),
    ] {
        assert_eq!(
            section(&[], &[("livecell.push_transport", json!(raw))])
                .expect(raw)
                .push_transport(),
            expected
        );
    }
    assert!(section(&[], &[("livecell.push_transport", json!("polling"))]).is_err());
}

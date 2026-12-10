use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ExposeSecret};
use kxed_plugins::mail::{
    MailConfig, MailPlugin, MailTlsMode, DEFAULT_MAX_ATTACHMENT_BYTES, DEFAULT_MAX_RECIPIENTS,
};
use serde_json::json;
use std::time::Duration;

fn load_mail_config(overrides: &[(&str, serde_json::Value)]) -> Result<MailConfig, String> {
    let mut loader = ConfigLoader::testing();
    for (key, value) in overrides {
        loader = loader
            .with_override(key, value.clone())
            .map_err(|error| error.to_string())?;
    }
    let repo = loader.load().map_err(|error| error.to_string())?;
    repo.config::<MailConfig>()
        .map(|arc| (*arc).clone())
        .map_err(|error| error.to_string())
}

#[test]
fn mail_config_uses_safe_defaults_and_supports_overrides() {
    let defaults = load_mail_config(&[]).unwrap();
    assert_eq!(defaults.smtp_host, "127.0.0.1");
    assert_eq!(defaults.smtp_port, 587);
    assert_eq!(defaults.tls_mode, MailTlsMode::StartTls);
    assert!(!defaults.allow_insecure_plaintext);
    assert_eq!(defaults.connect_timeout, Duration::from_secs(5));
    assert_eq!(defaults.send_timeout, Duration::from_secs(30));
    assert_eq!(defaults.max_recipients, DEFAULT_MAX_RECIPIENTS);
    assert_eq!(defaults.max_attachment_bytes, DEFAULT_MAX_ATTACHMENT_BYTES);
    assert_eq!(defaults.pool_max_connections, 10);
    assert_eq!(defaults.pool_min_idle_connections, 0);
    assert_eq!(defaults.pool_idle_timeout, Duration::from_secs(60));
    assert!(!defaults.verify_on_startup);

    let custom = load_mail_config(&[
        ("mail.smtp.smtp_host", json!("smtp.example.com")),
        ("mail.smtp.smtp_port", json!(465)),
        ("mail.smtp.tls_mode", json!("implicit")),
        ("mail.smtp.username", json!("mailer")),
        ("mail.smtp.password", json!("super-secret-pass")),
        ("mail.smtp.from_address", json!("noreply@example.com")),
        ("mail.smtp.from_name", json!("Acme Mailer")),
        ("mail.smtp.connect_timeout", json!("2s")),
        ("mail.smtp.send_timeout", json!("15s")),
        ("mail.smtp.max_recipients", json!(25)),
        ("mail.smtp.max_attachment_bytes", json!(5_242_880)),
        ("mail.smtp.pool_max_connections", json!(16)),
        ("mail.smtp.pool_min_idle_connections", json!(2)),
        ("mail.smtp.pool_idle_timeout", json!("120s")),
        ("mail.smtp.helo_domain", json!("app.example.com")),
    ])
    .unwrap();
    assert_eq!(custom.smtp_host, "smtp.example.com");
    assert_eq!(custom.smtp_port, 465);
    assert_eq!(custom.tls_mode, MailTlsMode::Implicit);
    assert_eq!(
        custom.password.as_ref().unwrap().expose_secret(),
        "super-secret-pass"
    );
    let debug = format!("{custom:?}");
    assert!(!debug.contains("super-secret-pass"), "{debug}");
}

#[test]
fn plaintext_tls_none_is_allowed_for_loopback_and_rejected_for_remote_unless_explicit() {
    for host in ["127.0.0.1", "localhost", "::1", "[::1]"] {
        let loaded = load_mail_config(&[
            ("mail.smtp.smtp_host", json!(host)),
            ("mail.smtp.smtp_port", json!(2525)),
            ("mail.smtp.tls_mode", json!("none")),
        ]);
        assert!(loaded.is_ok(), "loopback {host} must succeed: {loaded:?}");
    }

    let denied = load_mail_config(&[
        ("mail.smtp.smtp_host", json!("smtp.example.com")),
        ("mail.smtp.tls_mode", json!("none")),
    ])
    .unwrap_err();
    assert!(denied.contains("allow_insecure_plaintext"), "{denied}");

    let allowed = load_mail_config(&[
        ("mail.smtp.smtp_host", json!("smtp.example.com")),
        ("mail.smtp.tls_mode", json!("none")),
        ("mail.smtp.allow_insecure_plaintext", json!(true)),
    ]);
    assert!(allowed.is_ok(), "{allowed:?}");
}

#[test]
fn half_credentials_and_password_errors_never_echo_the_secret() {
    let secret = "top-secret-smtp-token-987654";
    let only_pass = load_mail_config(&[("mail.smtp.password", json!(secret))]).unwrap_err();
    assert!(only_pass.contains("username and password"), "{only_pass}");
    assert!(!only_pass.contains(secret), "{only_pass}");

    let injected_pass = load_mail_config(&[
        ("mail.smtp.username", json!("user")),
        ("mail.smtp.password", json!("secret-part\r\nQUIT")),
    ])
    .unwrap_err();
    assert!(injected_pass.contains("password"), "{injected_pass}");
    assert!(!injected_pass.contains("secret-part"), "{injected_pass}");

    let only_user = load_mail_config(&[("mail.smtp.username", json!("user"))]).unwrap_err();
    assert!(only_user.contains("username and password"), "{only_user}");
}

#[test]
fn invalid_sender_timeouts_and_pool_bounds_are_rejected() {
    let cases: &[(&[(&str, serde_json::Value)], &str)] = &[
        (&[("mail.smtp.smtp_port", json!(0))], "smtp_port"),
        (
            &[("mail.smtp.from_name", json!("No Address"))],
            "from_name requires from_address",
        ),
        (
            &[("mail.smtp.from_address", json!("bad-email"))],
            "from_address",
        ),
        (
            &[
                ("mail.smtp.connect_timeout", json!("10s")),
                ("mail.smtp.send_timeout", json!("5s")),
            ],
            "send_timeout",
        ),
        (&[("mail.smtp.max_recipients", json!(0))], "max_recipients"),
        (
            &[
                ("mail.smtp.pool_max_connections", json!(4)),
                ("mail.smtp.pool_min_idle_connections", json!(5)),
            ],
            "pool_min_idle_connections",
        ),
        (&[("mail.smtp.unknown_key", json!(true))], "unknown field"),
    ];
    for (overrides, needle) in cases {
        let error = load_mail_config(overrides).unwrap_err();
        assert!(
            error.contains(needle),
            "expected {needle:?} in error {error:?} for {overrides:?}"
        );
    }
}

#[tokio::test]
async fn config_check_preflight_and_start_give_the_same_failure_on_bad_config() {
    let repo = ConfigLoader::testing()
        .with_override("mail.smtp.smtp_host", "smtp.example.com")
        .unwrap()
        .with_override("mail.smtp.tls_mode", "none")
        .unwrap()
        .load()
        .unwrap();
    let probe = ProcessLocalProbe::new(repo, Vec::new());
    let plugin = MailPlugin::new();
    let preflight = plugin.check_config(&probe).unwrap_err();

    let boot = PluginHarness::new()
        .config_override("mail.smtp.smtp_host", "smtp.example.com")
        .config_override("mail.smtp.tls_mode", "none")
        .plugin(MailPlugin::new())
        .boot()
        .await;
    let boot_err = match boot {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail on remote plaintext tls_mode=none");
        }
        Err(error) => error,
    };
    assert!(
        preflight.to_string().contains("allow_insecure_plaintext"),
        "{preflight}"
    );
    assert!(
        boot_err.to_string().contains("allow_insecure_plaintext"),
        "{boot_err}"
    );
}

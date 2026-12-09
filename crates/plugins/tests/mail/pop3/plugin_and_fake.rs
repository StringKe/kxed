use crate::mock_server::{MockMessage, MockPop3Config, MockPop3Server, MockTlsMode};
use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use kxed_plugins::mail::pop3::Pop3Fake;
use kxed_plugins::mail::{AppCtxMail, MailError, MailPlugin};
use metrics_exporter_prometheus::PrometheusBuilder;
use std::collections::HashSet;
use std::time::{Duration, Instant};

#[tokio::test]
async fn pop3_plugin_provides_app_ctx_pop3_and_inherits_deadline() {
    let fake = Pop3Fake::new();
    fake.push_simple(
        "u-1",
        "a@example.com",
        "b@example.com",
        "Plugin Mail",
        "body text",
    );

    let mut running = PluginHarness::new()
        .plugin(MailPlugin::new().with_pop3_fake(fake.clone()))
        .boot()
        .await
        .unwrap();

    let ctx = AppCtx::new(running.app_state());
    let client = ctx.pop3().unwrap();
    let mails = client.fetch_new_since(&HashSet::new()).await.unwrap();
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0].mail.subject.as_deref(), Some("Plugin Mail"));

    let expired_ctx =
        AppCtx::new(running.app_state()).with_deadline(Instant::now() - Duration::from_secs(1));
    let expired_err = expired_ctx.pop3().unwrap().noop().await.unwrap_err();
    assert_eq!(expired_err, MailError::DeadlineExceeded);
    assert!(expired_err.is_retryable());

    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn pop3_plugin_verify_on_startup_probes_real_loopback_server() {
    let server = MockPop3Server::spawn(
        MockPop3Config {
            tls: MockTlsMode::Plain,
            expected_user: Some("svc".to_owned()),
            expected_pass: Some("pw".to_owned()),
            expected_xoauth2_b64: None,
            drop_once_on_cmd: None,
        },
        vec![MockMessage {
            uid: "u-start".to_owned(),
            raw: b"From: a@example.com\r\nTo: b@example.com\r\nSubject: Ready\r\n\r\nhi".to_vec(),
        }],
    )
    .await;

    let mut running = PluginHarness::new()
        .config_override("mail.pop3.host", "127.0.0.1")
        .config_override("mail.pop3.port", server.port)
        .config_override("mail.pop3.tls_mode", "none")
        .config_override("mail.pop3.username", "svc")
        .config_override("mail.pop3.password", "pw")
        .plugin(MailPlugin::new().with_pop3_verify_on_startup(true))
        .boot()
        .await
        .unwrap();

    let ctx = AppCtx::new(running.app_state());
    assert_eq!(ctx.pop3().unwrap().stat().await.unwrap().message_count, 1);
    assert!(server.transcript().iter().any(|line| line == "NOOP"));
    running.shutdown().await.unwrap();
}

#[test]
fn pop3_prometheus_metrics_record_ops_outcomes_and_message_bytes() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    metrics::with_local_recorder(&recorder, || {
        runtime.block_on(async {
            let fake = Pop3Fake::new();
            fake.push_simple("m-1", "a@example.com", "b@example.com", "Metrics", "hello");
            fake.fail_next(MailError::Rejected {
                status: None,
                reason: "-ERR denied".to_owned(),
            });
            let mut running = PluginHarness::new()
                .plugin(MailPlugin::new().with_pop3_fake(fake))
                .boot()
                .await
                .unwrap();
            let client = AppCtx::new(running.app_state()).pop3().unwrap();
            assert!(client.noop().await.is_err());
            let mail = client.retrieve(1).await.unwrap();
            assert_eq!(mail.subject.as_deref(), Some("Metrics"));
            running.shutdown().await.unwrap();
        });
    });

    let rendered = handle.render();
    assert!(
        rendered.contains("kxed_mail_pop3_ops_total{op=\"noop\",outcome=\"rejected\"} 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_mail_pop3_ops_total{op=\"retrieve\",outcome=\"ok\"} 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_mail_pop3_message_bytes_count 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_mail_pop3_in_flight 0"),
        "{rendered}"
    );
}

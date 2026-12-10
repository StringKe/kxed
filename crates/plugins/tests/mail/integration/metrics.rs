use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use kxed_plugins::mail::{
    AppCtxMail, MailAttachment, MailError, MailFake, MailMessage, MailPlugin,
};
use metrics_exporter_prometheus::PrometheusBuilder;
use tokio::net::TcpListener;

#[tokio::test]
async fn verify_on_startup_fails_boot_when_smtp_endpoint_is_unreachable() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let unused_port = listener.local_addr().unwrap().port();
    drop(listener);

    let boot = PluginHarness::new()
        .config_override("mail.smtp.smtp_host", "127.0.0.1")
        .config_override("mail.smtp.smtp_port", unused_port)
        .config_override("mail.smtp.tls_mode", "none")
        .config_override("mail.smtp.connect_timeout", "300ms")
        .config_override("mail.smtp.verify_on_startup", true)
        .plugin(MailPlugin::new())
        .boot()
        .await;
    match boot {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail when verify_on_startup cannot reach SMTP");
        }
        Err(error) => assert!(
            error
                .to_string()
                .contains("mail.smtp readiness check failed"),
            "{error}"
        ),
    }
}

#[test]
fn mail_prometheus_metrics_record_outcomes_duration_attachments_and_zero_in_flight() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    metrics::with_local_recorder(&recorder, || {
        runtime.block_on(async {
            let fake = MailFake::new();
            fake.fail_next(MailError::Rejected {
                status: Some(550),
                reason: "rejected".to_owned(),
            });
            let mut running = PluginHarness::new()
                .config_override("mail.smtp.from_address", "noreply@example.com")
                .plugin(MailPlugin::fake(fake.clone()))
                .boot()
                .await
                .unwrap();
            let mailer = AppCtx::new(running.app_state()).mailer().unwrap();
            let message = MailMessage::new()
                .to("ada@example.com")
                .subject("Metrics")
                .text("body")
                .attachment(MailAttachment::bytes(
                    "a.txt",
                    "text/plain",
                    b"12345".as_slice(),
                ));
            assert!(mailer.send(message.clone()).await.is_err());
            mailer.send(message).await.unwrap();
            running.shutdown().await.unwrap();
        });
    });

    let rendered = handle.render();
    assert!(
        rendered.contains("kxed_mail_send_total{outcome=\"ok\"} 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_mail_send_total{outcome=\"rejected\"} 1"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_mail_send_duration_seconds_count 2"),
        "{rendered}"
    );
    assert!(
        rendered.contains("kxed_mail_attachment_bytes_count 1"),
        "{rendered}"
    );
    assert!(rendered.contains("kxed_mail_in_flight 0"), "{rendered}");
}

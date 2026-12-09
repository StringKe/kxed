use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, CallFailure, FailureClass, StatusCode};
use kxed_plugins::mail::{
    AppCtxMail, MailAttachment, MailError, MailFake, MailMessage, MailPlugin,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// 启动本机轻量级模拟 SMTP 服务器：`data_reply` 控制 `DATA` 结束行后的响应码（如 `250 OK`、`451 Try later`、`550 Rejected`）。
async fn spawn_mock_smtp(data_reply: &'static str) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let delivered = Arc::new(AtomicUsize::new(0));
    let counter = delivered.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let counter = counter.clone();
            tokio::spawn(async move {
                let (read_half, mut writer) = stream.into_split();
                let mut reader = BufReader::new(read_half);
                let _ = writer.write_all(b"220 mock.local ESMTP\r\n").await;
                let mut line = String::new();
                while let Ok(read) = reader.read_line(&mut line).await {
                    if read == 0 {
                        break;
                    }
                    let upper = line.trim().to_ascii_uppercase();
                    if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                        let _ = writer.write_all(b"250-mock.local\r\n250 OK\r\n").await;
                    } else if upper.starts_with("MAIL FROM:")
                        || upper.starts_with("RCPT TO:")
                        || upper.starts_with("NOOP")
                        || upper.starts_with("RSET")
                    {
                        let _ = writer.write_all(b"250 OK\r\n").await;
                    } else if upper == "DATA" {
                        let _ = writer
                            .write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                            .await;
                        let mut body_line = String::new();
                        while let Ok(n) = reader.read_line(&mut body_line).await {
                            if n == 0 || body_line == ".\r\n" || body_line == ".\n" {
                                break;
                            }
                            body_line.clear();
                        }
                        if data_reply.starts_with("250") {
                            counter.fetch_add(1, Ordering::SeqCst);
                        }
                        let _ = writer
                            .write_all(format!("{data_reply}\r\n").as_bytes())
                            .await;
                    } else if upper == "QUIT" {
                        let _ = writer.write_all(b"221 Bye\r\n").await;
                        break;
                    } else {
                        let _ = writer.write_all(b"500 Unknown command\r\n").await;
                    }
                    line.clear();
                }
            });
        }
    });
    (port, delivered)
}

#[tokio::test]
async fn mail_fake_records_messages_and_supports_fault_injection() {
    let fake = MailFake::new();
    fake.fail_next(MailError::Transient {
        status: Some(451),
        reason: "temporary congestion".to_owned(),
    });
    let mut running = PluginHarness::new()
        .config_override("mail.smtp.from_address", "noreply@example.com")
        .config_override("mail.smtp.from_name", "Acme")
        .plugin(MailPlugin::fake(fake.clone()))
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let mailer = ctx.mailer().unwrap();

    let first = MailMessage::new()
        .to("alice@example.com")
        .cc("ops@example.com")
        .subject("Welcome")
        .text("Plain welcome")
        .html("<p>HTML welcome</p>")
        .message_id("<welcome-1@example.com>")
        .header("X-Tenant", "acme")
        .attachment(
            MailAttachment::bytes("logo.png", "image/png", vec![0x89, 0x50, 0x4e, 0x47])
                .inline_cid("logo"),
        )
        .attachment(MailAttachment::bytes(
            "guide.txt",
            "text/plain",
            b"hello".as_slice(),
        ));

    let err = mailer.send(first.clone()).await.unwrap_err();
    assert_eq!(err.smtp_status(), Some(451));
    assert!(err.is_retryable());
    assert_eq!(err.class(), FailureClass::NotExecuted);
    fake.assert_nothing_sent();
    assert_eq!(fake.attempts().len(), 1);

    let receipt = mailer.send(first).await.unwrap();
    assert_eq!(receipt.recipient_count(), 2);
    assert_eq!(receipt.attachment_bytes(), 9);
    assert_eq!(receipt.message_id(), Some("<welcome-1@example.com>"));

    fake.assert_sent_count(1);
    fake.assert_sent_to("alice@example.com");
    fake.assert_sent_to("OPS@EXAMPLE.COM");
    fake.assert_sent(|mail| {
        mail.from().address() == "noreply@example.com"
            && mail.from().name() == Some("Acme")
            && mail.header("x-tenant") == Some("acme")
            && mail.attachments().len() == 2
            && mail.attachments()[0].inline_content_id() == Some("logo")
    });
    fake.assert_not_sent(|mail| mail.has_recipient("nobody@example.com"));
    assert_eq!(fake.attempts().len(), 2);
    running.shutdown().await.unwrap();
}

#[test]
fn mail_error_classification_and_app_err_mapping_match_contract() {
    let cases = [
        (
            MailError::InvalidRequest {
                reason: "bad host secret.internal".to_owned(),
            },
            StatusCode::BAD_REQUEST,
            "mail_invalid_request",
            FailureClass::Settled,
        ),
        (
            MailError::AttachmentNotFound {
                key: "secret/a.pdf".to_owned(),
            },
            StatusCode::NOT_FOUND,
            "mail_attachment_not_found",
            FailureClass::Settled,
        ),
        (
            MailError::AttachmentUnavailable {
                reason: "s3.internal 503".to_owned(),
            },
            StatusCode::SERVICE_UNAVAILABLE,
            "mail_attachment_unavailable",
            FailureClass::NotExecuted,
        ),
        (
            MailError::DeadlineExceeded,
            StatusCode::SERVICE_UNAVAILABLE,
            "mail_deadline_exceeded",
            FailureClass::NotExecuted,
        ),
        (
            MailError::Transient {
                status: Some(421),
                reason: "smtp.internal busy".to_owned(),
            },
            StatusCode::SERVICE_UNAVAILABLE,
            "mail_unavailable",
            FailureClass::NotExecuted,
        ),
        (
            MailError::Timeout {
                reason: "smtp.internal timed out".to_owned(),
            },
            StatusCode::GATEWAY_TIMEOUT,
            "mail_timeout",
            FailureClass::Indeterminate,
        ),
        (
            MailError::Interrupted {
                reason: "smtp.internal reset".to_owned(),
            },
            StatusCode::BAD_GATEWAY,
            "mail_interrupted",
            FailureClass::Indeterminate,
        ),
        (
            MailError::Rejected {
                status: Some(550),
                reason: "user unknown at smtp.internal".to_owned(),
            },
            StatusCode::BAD_GATEWAY,
            "mail_rejected",
            FailureClass::Settled,
        ),
    ];
    for (error, status, code, class) in cases {
        assert_eq!(error.code(), code);
        assert_eq!(error.class(), class);
        assert_eq!(error.is_permanent(), class == FailureClass::Settled);
        assert_eq!(error.is_retryable(), class != FailureClass::Settled);
        let app = AppErr::from(error);
        assert_eq!(app.status(), status);
        assert_eq!(app.code(), Some(code));
        assert_eq!(app.class(), class);
        assert!(!app.to_string().contains("internal"), "{app}");
    }
}

#[tokio::test]
async fn real_smtp_transport_delivers_verifies_on_startup_and_classifies_4xx_vs_5xx() {
    let (ok_port, hits) = spawn_mock_smtp("250 2.0.0 Queued").await;
    let mut running = PluginHarness::new()
        .config_override("mail.smtp.smtp_host", "127.0.0.1")
        .config_override("mail.smtp.smtp_port", ok_port)
        .config_override("mail.smtp.tls_mode", "none")
        .config_override("mail.smtp.from_address", "sender@example.com")
        .config_override("mail.smtp.verify_on_startup", true)
        .plugin(MailPlugin::new())
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let mailer = ctx.mailer().unwrap();
    mailer.check_connection().await.unwrap();
    mailer
        .send(
            MailMessage::new()
                .to("receiver@example.com")
                .subject("Real SMTP")
                .text("Hello over loopback SMTP"),
        )
        .await
        .unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    running.shutdown().await.unwrap();

    let (transient_port, _) = spawn_mock_smtp("451 4.7.1 Try again later").await;
    let mut running = PluginHarness::new()
        .config_override("mail.smtp.smtp_host", "127.0.0.1")
        .config_override("mail.smtp.smtp_port", transient_port)
        .config_override("mail.smtp.tls_mode", "none")
        .config_override("mail.smtp.from_address", "sender@example.com")
        .plugin(MailPlugin::new())
        .boot()
        .await
        .unwrap();
    let err = AppCtx::new(running.app_state())
        .mailer()
        .unwrap()
        .send(
            MailMessage::new()
                .to("receiver@example.com")
                .subject("Transient")
                .text("Body"),
        )
        .await
        .unwrap_err();
    assert_eq!(err.smtp_status(), Some(451));
    assert_eq!(err.class(), FailureClass::NotExecuted);
    assert_eq!(err.code(), "mail_unavailable");
    running.shutdown().await.unwrap();

    let (rejected_port, _) = spawn_mock_smtp("550 5.1.1 Mailbox unavailable").await;
    let mut running = PluginHarness::new()
        .config_override("mail.smtp.smtp_host", "127.0.0.1")
        .config_override("mail.smtp.smtp_port", rejected_port)
        .config_override("mail.smtp.tls_mode", "none")
        .config_override("mail.smtp.from_address", "sender@example.com")
        .plugin(MailPlugin::new())
        .boot()
        .await
        .unwrap();
    let err = AppCtx::new(running.app_state())
        .mailer()
        .unwrap()
        .send(
            MailMessage::new()
                .to("receiver@example.com")
                .subject("Rejected")
                .text("Body"),
        )
        .await
        .unwrap_err();
    assert_eq!(err.smtp_status(), Some(550));
    assert_eq!(err.class(), FailureClass::Settled);
    assert_eq!(err.code(), "mail_rejected");
    running.shutdown().await.unwrap();
}

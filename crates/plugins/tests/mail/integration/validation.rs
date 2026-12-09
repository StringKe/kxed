use kxed_core::testing::PluginHarness;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use kxed_plugins::mail::{
    MailAddress, MailAttachment, MailConfig, MailError, MailFake, MailMessage, MailPlugin, Mailer,
};

#[test]
fn email_address_parser_validates_format_and_rejects_injection() {
    let plain = MailAddress::parse("alice@example.com").unwrap();
    assert_eq!(plain.address(), "alice@example.com");
    assert_eq!(plain.name(), None);

    let named = MailAddress::parse("Alice <alice@example.com>").unwrap();
    assert_eq!(named.address(), "alice@example.com");
    assert_eq!(named.name(), Some("Alice"));

    let explicit = MailAddress::named("O'Connor, Bob", "bob@example.com").unwrap();
    assert_eq!(explicit.name(), Some("O'Connor, Bob"));
    assert_eq!(explicit.address(), "bob@example.com");

    for bad in [
        "",
        "not-an-email",
        "alice@example.com, bob@example.com",
        "alice@example.com\r\nBcc: evil@attacker.test",
        "alice@example.com\nSubject: forged",
        "Alice <alice@example.com> <evil@attacker.test>",
        "Alice <bad>",
        "alice@example.com\0",
    ] {
        let error = MailAddress::parse(bad).unwrap_err();
        assert_eq!(error.code(), "mail_invalid_request", "input: {bad:?}");
        assert_eq!(error.class(), FailureClass::Settled);
    }
}

#[test]
fn header_crlf_injection_and_reserved_headers_are_blocked() {
    let cases = [
        MailMessage::new()
            .from("noreply@example.com")
            .to("alice@example.com")
            .subject("Hello\r\nBcc: evil@attacker.test")
            .text("body"),
        MailMessage::new()
            .from("noreply@example.com")
            .to("alice@example.com")
            .subject("Hello\nX-Injected: 1")
            .text("body"),
        MailMessage::new()
            .named_from("Acme\r\nBcc: evil@attacker.test", "noreply@example.com")
            .to("alice@example.com")
            .subject("Hi")
            .text("body"),
        MailMessage::new()
            .from("noreply@example.com")
            .to("alice@example.com")
            .reply_to("reply@example.com\r\nBcc: evil@attacker.test")
            .subject("Hi")
            .text("body"),
        MailMessage::new()
            .from("noreply@example.com")
            .to("alice@example.com")
            .subject("Hi")
            .text("body")
            .message_id("<id@example.com>\r\nBcc: evil@attacker.test"),
        MailMessage::new()
            .from("noreply@example.com")
            .to("alice@example.com")
            .subject("Hi")
            .text("body")
            .header("X-Trace", "ok\r\nBcc: evil@attacker.test"),
        MailMessage::new()
            .from("noreply@example.com")
            .to("alice@example.com")
            .subject("Hi")
            .text("body")
            .header("Bcc", "evil@attacker.test"),
        MailMessage::new()
            .from("noreply@example.com")
            .to("alice@example.com")
            .subject("Hi")
            .text("body")
            .attachment(MailAttachment::bytes(
                "evil.pdf\r\nContent-Type: text/html",
                "application/pdf",
                b"pdf".as_slice(),
            )),
        MailMessage::new()
            .from("noreply@example.com")
            .to("alice@example.com")
            .subject("Hi")
            .text("body")
            .attachment(MailAttachment::bytes(
                "../secret.txt",
                "text/plain",
                b"x".as_slice(),
            )),
        MailMessage::new()
            .from("noreply@example.com")
            .to("alice@example.com")
            .subject("Hi")
            .text("body")
            .attachment(MailAttachment::bytes(
                "report.pdf",
                "application/pdf\r\nX-Bad: 1",
                b"pdf".as_slice(),
            )),
    ];
    for message in cases {
        let error = message.validate().unwrap_err();
        assert_eq!(error.code(), "mail_invalid_request", "{error}");
        let app = AppErr::from(error);
        assert_eq!(app.status(), StatusCode::BAD_REQUEST);
        assert_eq!(app.code(), Some("mail_invalid_request"));
    }
}

#[tokio::test]
async fn recipient_count_and_attachment_size_limits_are_enforced_before_transport() {
    let fake = MailFake::new();
    let mut running = PluginHarness::new()
        .config_override("mail.smtp.from_address", "noreply@example.com")
        .config_override("mail.smtp.max_recipients", 3)
        .config_override("mail.smtp.max_attachment_bytes", 16)
        .plugin(MailPlugin::fake(fake.clone()))
        .boot()
        .await
        .unwrap();
    let mailer = running.require_state::<Mailer>().unwrap();

    let too_many = MailMessage::new()
        .to("a@example.com")
        .to("b@example.com")
        .cc("c@example.com")
        .bcc("d@example.com")
        .subject("Over limit")
        .text("hello");
    let err = mailer.send(too_many).await.unwrap_err();
    assert!(matches!(err, MailError::InvalidRequest { .. }), "{err}");
    assert_eq!(err.code(), "mail_invalid_request");

    let too_big = MailMessage::new()
        .to("a@example.com")
        .subject("Over attachment")
        .text("hello")
        .attachment(MailAttachment::bytes(
            "a.bin",
            "application/octet-stream",
            vec![1u8; 10],
        ))
        .attachment(MailAttachment::bytes(
            "b.bin",
            "application/octet-stream",
            vec![2u8; 7],
        ));
    let err = mailer.send(too_big).await.unwrap_err();
    assert!(matches!(err, MailError::InvalidRequest { .. }), "{err}");
    assert_eq!(err.code(), "mail_invalid_request");

    // 校验拦截的邮件绝不能进入 fake 的记录队列。
    fake.assert_nothing_sent();
    assert!(fake.attempts().is_empty());

    let boundary_ok = MailMessage::new()
        .to("a@example.com")
        .cc("b@example.com")
        .bcc("c@example.com")
        .subject("Exact boundary")
        .text("hello")
        .attachment(MailAttachment::bytes(
            "a.bin",
            "application/octet-stream",
            vec![1u8; 10],
        ))
        .attachment(MailAttachment::bytes(
            "b.bin",
            "application/octet-stream",
            vec![2u8; 6],
        ));
    let receipt = mailer.send(boundary_ok).await.unwrap();
    assert_eq!(receipt.recipient_count(), 3);
    assert_eq!(receipt.attachment_bytes(), 16);
    fake.assert_sent_count(1);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn missing_sender_recipient_or_body_fails_with_bad_request() {
    let fake = MailFake::new();
    let mailer = Mailer::fake(&fake);

    let no_from = MailMessage::new()
        .to("a@example.com")
        .subject("Hi")
        .text("body");
    assert_eq!(
        mailer.send(no_from).await.unwrap_err().code(),
        "mail_invalid_request"
    );

    let no_to = MailMessage::new()
        .from("noreply@example.com")
        .subject("Hi")
        .text("body");
    assert_eq!(
        mailer.send(no_to).await.unwrap_err().code(),
        "mail_invalid_request"
    );

    let no_body = MailMessage::new()
        .from("noreply@example.com")
        .to("a@example.com")
        .subject("Hi");
    assert_eq!(
        mailer.send(no_body).await.unwrap_err().code(),
        "mail_invalid_request"
    );

    let default_limit = MailConfig::default().max_recipients;
    let mut overflow = MailMessage::new()
        .from("noreply@example.com")
        .subject("Default 50 limit")
        .text("body");
    for index in 0..=default_limit {
        overflow = overflow.to(format!("u{index}@example.com"));
    }
    assert_eq!(
        overflow.validate().unwrap_err().code(),
        "mail_invalid_request"
    );
    fake.assert_nothing_sent();
}

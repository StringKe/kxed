use crate::mock_server::{MockMessage, MockPop3Config, MockPop3Server, MockTlsMode};
use crate::mock_tls::test_tls_client_config;
use kxed_core::{CallFailure, FailureClass, SecretString};
use kxed_plugins::mail::pop3::{Pop3AccountConfig, Pop3Client};
use kxed_plugins::mail::{MailAuth, MailError, MailTlsMode};
use std::collections::HashSet;

fn chinese_multipart_mail() -> Vec<u8> {
    concat!(
        "From: =?UTF-8?B?5byg5LiJ?= <zhangsan@example.com>\r\n",
        "To: ada@example.com\r\n",
        "Subject: =?UTF-8?B?5pyI5bqm6LSm5Y2V6YCa55+l?=\r\n",
        "Message-ID: <msg-cn-001@example.com>\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"bnd-pop3\"\r\n",
        "\r\n",
        "--bnd-pop3\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n",
        "\r\n",
        "你好，请查收附件中的月度账单。\r\n第二行详情。\r\n",
        "--bnd-pop3\r\n",
        "Content-Type: application/pdf; name=\"invoice.pdf\"\r\n",
        "Content-Disposition: attachment; filename=\"invoice.pdf\"\r\n",
        "Content-Transfer-Encoding: base64\r\n",
        "\r\n",
        "JVBERi0xLjQK\r\n",
        "--bnd-pop3--\r\n"
    )
    .as_bytes()
    .to_vec()
}

fn simple_mail(subject: &str, body: &str) -> Vec<u8> {
    format!(
        "From: sender@example.com\r\nTo: ada@example.com\r\nSubject: {subject}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}"
    )
    .into_bytes()
}

#[tokio::test]
async fn pop3s_implicit_tls_user_pass_stat_uidl_list_top_retr_chinese_attachment() {
    let server = MockPop3Server::spawn(
        MockPop3Config {
            tls: MockTlsMode::Implicit,
            expected_user: Some("ada@example.com".to_owned()),
            expected_pass: Some("s3cr3t".to_owned()),
            expected_xoauth2_b64: None,
            drop_once_on_cmd: None,
        },
        vec![
            MockMessage {
                uid: "uid-cn-1".to_owned(),
                raw: chinese_multipart_mail(),
            },
            MockMessage {
                uid: "uid-en-2".to_owned(),
                raw: simple_mail("Hello", "line-a\r\nline-b\r\nline-c"),
            },
        ],
    )
    .await;

    let account = Pop3AccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::Implicit)
        .with_tls_config(test_tls_client_config())
        .with_auth(MailAuth::password(
            "ada@example.com",
            SecretString::from("s3cr3t"),
        ));

    let client = Pop3Client::connect(&account).await.unwrap();
    client.noop().await.unwrap();

    let stat = client.stat().await.unwrap();
    assert_eq!(stat.message_count, 2);
    assert!(stat.total_bytes > 100);

    let uidls = client.uidl().await.unwrap();
    assert_eq!(uidls.len(), 2);
    assert_eq!(uidls[0].uid, "uid-cn-1");
    assert_eq!(client.uidl_one(2).await.unwrap().uid, "uid-en-2");

    let list = client.list().await.unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(client.list_one(1).await.unwrap().size, list[0].size);

    let top = client.top(2, 1).await.unwrap();
    let top_text = String::from_utf8_lossy(&top);
    assert!(top_text.contains("Subject: Hello"));
    assert!(top_text.contains("line-a"));
    assert!(!top_text.contains("line-b"));

    let mail = client.retrieve(1).await.unwrap();
    assert_eq!(mail.subject.as_deref(), Some("月度账单通知"));
    assert!(mail.text_body.as_deref().unwrap().contains("月度账单"));
    assert_eq!(mail.attachments.len(), 1);
    assert_eq!(mail.attachments[0].filename.as_deref(), Some("invoice.pdf"));
    assert_eq!(mail.attachments[0].data.as_ref(), b"%PDF-1.4\n");

    client.quit().await.unwrap();
}

#[tokio::test]
async fn pop3_stls_upgrade_and_xoauth2_auth() {
    let expected_b64 = "dXNlcj1hZGFAZXhhbXBsZS5jb20BYXV0aD1CZWFyZXIgdG9rLW9hdXRoMgEB";
    let server = MockPop3Server::spawn(
        MockPop3Config {
            tls: MockTlsMode::StartTls,
            expected_user: None,
            expected_pass: None,
            expected_xoauth2_b64: Some(expected_b64.to_owned()),
            drop_once_on_cmd: None,
        },
        vec![MockMessage {
            uid: "uid-stls-1".to_owned(),
            raw: simple_mail("STLS Mail", "encrypted body"),
        }],
    )
    .await;

    let account = Pop3AccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::StartTls)
        .with_tls_config(test_tls_client_config())
        .with_auth(MailAuth::oauth2(
            "ada@example.com",
            SecretString::from("tok-oauth2"),
        ));

    let client = Pop3Client::connect(&account).await.unwrap();
    let mail = client.retrieve(1).await.unwrap();
    assert_eq!(mail.subject.as_deref(), Some("STLS Mail"));
    client.quit().await.unwrap();

    let log = server.transcript();
    assert!(log.iter().any(|l| l == "STLS"), "{log:?}");
    assert!(
        log.iter().any(|l| l.starts_with("AUTH XOAUTH2 ")),
        "{log:?}"
    );
}

#[tokio::test]
async fn pop3_rset_undoes_delete_and_quit_commits_delete() {
    let server = MockPop3Server::spawn(
        MockPop3Config {
            tls: MockTlsMode::Plain,
            expected_user: Some("u".to_owned()),
            expected_pass: Some("p".to_owned()),
            expected_xoauth2_b64: None,
            drop_once_on_cmd: None,
        },
        vec![
            MockMessage {
                uid: "uid-1".to_owned(),
                raw: simple_mail("One", "1"),
            },
            MockMessage {
                uid: "uid-2".to_owned(),
                raw: simple_mail("Two", "2"),
            },
        ],
    )
    .await;

    let account = Pop3AccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::None)
        .with_auth(MailAuth::password("u", SecretString::from("p")));

    let client = Pop3Client::connect(&account).await.unwrap();
    client.delete(1).await.unwrap();
    client.reset().await.unwrap();
    assert_eq!(client.stat().await.unwrap().message_count, 2);

    client.delete(1).await.unwrap();
    client.quit().await.unwrap();
    assert_eq!(server.remaining_uids(), vec!["uid-2".to_owned()]);

    let reconnected = Pop3Client::connect(&account).await.unwrap();
    let uidls = reconnected.uidl().await.unwrap();
    assert_eq!(uidls.len(), 1);
    assert_eq!(uidls[0].uid, "uid-2");
    reconnected.quit().await.unwrap();
}

#[tokio::test]
async fn pop3_negative_auth_failure_seen_uidl_skip_and_oversized_rejected_before_retr() {
    let server = MockPop3Server::spawn(
        MockPop3Config {
            tls: MockTlsMode::Plain,
            expected_user: Some("ada".to_owned()),
            expected_pass: Some("good-pass".to_owned()),
            expected_xoauth2_b64: None,
            drop_once_on_cmd: None,
        },
        vec![
            MockMessage {
                uid: "uid-seen".to_owned(),
                raw: simple_mail("Seen", "old"),
            },
            MockMessage {
                uid: "uid-small".to_owned(),
                raw: simple_mail("Small", "ok"),
            },
            MockMessage {
                uid: "uid-huge".to_owned(),
                raw: simple_mail("Huge", &"x".repeat(2048)),
            },
        ],
    )
    .await;

    let bad_auth = Pop3AccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::None)
        .with_auth(MailAuth::password("ada", SecretString::from("wrong-pass")));
    let auth_err = Pop3Client::connect(&bad_auth).await.unwrap_err();
    assert!(
        matches!(auth_err, MailError::Rejected { .. }),
        "{auth_err:?}"
    );
    assert!(auth_err.is_permanent());
    assert_eq!(auth_err.class(), FailureClass::Settled);

    let ok_account = Pop3AccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::None)
        .with_auth(MailAuth::password("ada", SecretString::from("good-pass")))
        .with_max_message_bytes(512);
    let client = Pop3Client::connect(&ok_account).await.unwrap();

    let mut seen = HashSet::from(["uid-seen".to_owned(), "uid-huge".to_owned()]);
    let new_mails = client.fetch_new_since(&seen).await.unwrap();
    assert_eq!(new_mails.len(), 1);
    assert_eq!(new_mails[0].uid, "uid-small");

    seen.remove("uid-huge");
    let huge_err = client.fetch_new_since(&seen).await.unwrap_err();
    assert!(
        matches!(huge_err, MailError::InvalidRequest { .. }),
        "{huge_err:?}"
    );
    assert!(huge_err.is_permanent());
    assert!(
        !server.transcript().iter().any(|l| l == "RETR 3"),
        "RETR 3 must not be sent for oversized message: {:?}",
        server.transcript()
    );
    client.quit().await.unwrap();
}

#[tokio::test]
async fn pop3_negative_remote_plaintext_rejected_and_disconnect_retry_classification() {
    let remote = Pop3AccountConfig::new("pop.example.com", 110).with_tls_mode(MailTlsMode::None);
    let guard_err = Pop3Client::connect(&remote).await.unwrap_err();
    assert!(guard_err.is_permanent());
    assert!(guard_err.to_string().contains("allow_insecure_plaintext"));

    let server = MockPop3Server::spawn(
        MockPop3Config {
            tls: MockTlsMode::Plain,
            expected_user: Some("ada".to_owned()),
            expected_pass: Some("pass".to_owned()),
            expected_xoauth2_b64: None,
            drop_once_on_cmd: Some("STAT".to_owned()),
        },
        vec![MockMessage {
            uid: "uid-1".to_owned(),
            raw: simple_mail("After Drop", "recovered"),
        }],
    )
    .await;

    let account = Pop3AccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::None)
        .with_auth(MailAuth::password("ada", SecretString::from("pass")));
    let client = Pop3Client::connect(&account).await.unwrap();

    let drop_err = client.stat().await.unwrap_err();
    assert!(
        matches!(drop_err, MailError::Interrupted { .. }),
        "{drop_err:?}"
    );
    assert!(drop_err.is_retryable());
    assert_eq!(drop_err.class(), FailureClass::Indeterminate);

    let recovered = client.stat().await.unwrap();
    assert_eq!(recovered.message_count, 1);
    client.quit().await.unwrap();
}

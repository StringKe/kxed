use crate::mock_server::{MockImapServer, MockTlsMode};
use crate::tls_fixture::client_tls_config;
use kxed_core::{CallFailure, FailureClass, SecretString};
use kxed_plugins::mail::imap::{
    is_uid_validity_changed, ImapAccountConfig, ImapClient, ImapUidCursor,
};
use kxed_plugins::mail::{MailAuth, MailError, MailTlsMode};

fn simple_mail(body: &str) -> Vec<u8> {
    format!(
        "From: a@example.com\r\nTo: ada@example.com\r\nSubject: Test\r\nContent-Type: text/plain\r\n\r\n{body}"
    )
    .into_bytes()
}

#[tokio::test]
async fn auth_failure_returns_non_retryable_rejected_for_login_and_xoauth2() {
    let server = MockImapServer::start(MockTlsMode::Implicit).await;

    let bad_pass = ImapAccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::Implicit)
        .with_tls_config(client_tls_config())
        .with_auth(MailAuth::password(
            "ada@example.com",
            SecretString::from("wrong-pass"),
        ));
    let err = ImapClient::connect(&bad_pass)
        .unwrap()
        .noop()
        .await
        .unwrap_err();
    assert!(matches!(err, MailError::Rejected { .. }), "{err}");
    assert_eq!(err.class(), FailureClass::Settled);
    assert!(!err.is_retryable());

    let bad_oauth = ImapAccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::Implicit)
        .with_tls_config(client_tls_config())
        .with_auth(MailAuth::oauth2(
            "ada@example.com",
            SecretString::from("expired-token"),
        ));
    let err = ImapClient::connect(&bad_oauth)
        .unwrap()
        .noop()
        .await
        .unwrap_err();
    assert!(matches!(err, MailError::Rejected { .. }), "{err}");
    assert_eq!(err.class(), FailureClass::Settled);
    assert!(!err.is_retryable());
}

#[tokio::test]
async fn uid_validity_change_returns_explicit_reset_error() {
    let server = MockImapServer::start(MockTlsMode::Implicit).await;
    server.inject_message("INBOX", simple_mail("msg 1"), &[]);
    let account = ImapAccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::Implicit)
        .with_tls_config(client_tls_config())
        .with_auth(MailAuth::password(
            "ada@example.com",
            SecretString::from("s3cr3t"),
        ));
    let client = ImapClient::connect(&account).unwrap();

    let batch = client
        .fetch_since_uid("INBOX", ImapUidCursor::initial())
        .await
        .unwrap();
    assert_eq!(batch.next_cursor.uid_validity, Some(10));

    server.bump_uid_validity("INBOX", 99);
    let err = client
        .fetch_since_uid("INBOX", batch.next_cursor)
        .await
        .unwrap_err();
    assert!(is_uid_validity_changed(&err), "{err}");
    assert_eq!(err.class(), FailureClass::Settled);
}

#[tokio::test]
async fn oversized_message_rejected_before_body_download() {
    let server = MockImapServer::start(MockTlsMode::Implicit).await;
    let big_uid = server.inject_message("INBOX", simple_mail(&"A".repeat(2048)), &[]);
    let account = ImapAccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::Implicit)
        .with_tls_config(client_tls_config())
        .with_auth(MailAuth::password(
            "ada@example.com",
            SecretString::from("s3cr3t"),
        ))
        .with_max_message_bytes(256);
    let client = ImapClient::connect(&account).unwrap();

    let err = client.fetch_uid("INBOX", big_uid).await.unwrap_err();
    assert!(matches!(err, MailError::InvalidRequest { .. }), "{err}");
    assert!(err.to_string().contains("max_message_bytes"), "{err}");
    assert_eq!(
        server.body_fetch_count(),
        0,
        "oversized message must be rejected on RFC822.SIZE before BODY.PEEK[]"
    );
}

#[test]
fn non_loopback_plaintext_rejected_by_guard() {
    let account = ImapAccountConfig::new("imap.example.com", 143)
        .with_tls_mode(MailTlsMode::None)
        .with_auth(MailAuth::password(
            "ada@example.com",
            SecretString::from("s3cr3t"),
        ));
    let err = ImapClient::connect(&account).unwrap_err();
    assert!(matches!(err, MailError::InvalidRequest { .. }), "{err}");
    assert!(
        err.to_string().contains("allow_insecure_plaintext"),
        "{err}"
    );
}

#[tokio::test]
async fn mid_session_connection_drop_classified_as_retryable_interrupted() {
    let server = MockImapServer::start(MockTlsMode::Plain).await;
    let uid = server.inject_message("INBOX", simple_mail("hello"), &[]);
    server.set_drop_on_command(Some("UID FETCH"));

    let account = ImapAccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::None)
        .with_auth(MailAuth::password(
            "ada@example.com",
            SecretString::from("s3cr3t"),
        ));
    let client = ImapClient::connect(&account).unwrap();

    let err = client.fetch_uid("INBOX", uid).await.unwrap_err();
    assert!(matches!(err, MailError::Interrupted { .. }), "{err}");
    assert_eq!(err.class(), FailureClass::Indeterminate);
    assert!(err.is_retryable());
}

use crate::mail::imap::error::{map_auth_error, map_imap_error};
use crate::mail::imap::{
    ImapAccountConfig, ImapClient, ImapConfig, ImapFake, ImapIdleCancel, ImapIdleEvent,
    ImapUidCursor, is_uid_validity_changed,
};
use crate::mail::{MailAuth, MailError, MailTlsMode};
use async_imap::error::Error as AsyncImapError;
use kxed_core::{CallFailure, ConfigLoader, FailureClass, SecretString};
use serde_json::json;
use std::io;
use std::time::Duration;

fn sample_raw_mail(subject: &str, body: &str) -> Vec<u8> {
    format!(
        "From: Alice <alice@example.com>\r\n\
         To: Bob <bob@example.com>\r\n\
         Subject: {subject}\r\n\
         Message-ID: <msg-1@example.com>\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\r\n\
         {body}"
    )
    .into_bytes()
}

#[test]
fn imap_config_defaults_and_credentials_validation() {
    let repo = ConfigLoader::testing().load().unwrap();
    let cfg = repo.config::<ImapConfig>().unwrap();
    assert_eq!(cfg.host, "127.0.0.1");
    assert_eq!(cfg.port, 993);
    assert_eq!(cfg.tls_mode, MailTlsMode::Implicit);
    assert!(!cfg.allow_insecure_plaintext);
    assert!(cfg.mail_auth().is_none());

    let oauth_repo = ConfigLoader::testing()
        .with_override("mail.imap.host", json!("imap.example.com"))
        .unwrap()
        .with_override("mail.imap.username", json!("ada@example.com"))
        .unwrap()
        .with_override("mail.imap.oauth2_token", json!("ya29.secret"))
        .unwrap()
        .load()
        .unwrap();
    let oauth_cfg = oauth_repo.config::<ImapConfig>().unwrap();
    assert!(matches!(oauth_cfg.mail_auth(), MailAuth::OAuth2 { .. }));
    assert!(!format!("{oauth_cfg:?}").contains("ya29.secret"));

    let both_err = ConfigLoader::testing()
        .with_override("mail.imap.username", json!("ada@example.com"))
        .unwrap()
        .with_override("mail.imap.password", json!("p1"))
        .unwrap()
        .with_override("mail.imap.oauth2_token", json!("t1"))
        .unwrap()
        .load()
        .unwrap()
        .config::<ImapConfig>()
        .unwrap_err();
    assert!(both_err.to_string().contains("cannot both be set"));

    let remote_plain = ImapAccountConfig::new("imap.example.com", 143)
        .with_tls_mode(MailTlsMode::None)
        .validate()
        .unwrap_err();
    assert!(
        remote_plain
            .to_string()
            .contains("allow_insecure_plaintext")
    );
    assert!(remote_plain.is_permanent());
}

#[test]
fn imap_error_mapping_preserves_call_failure_classification() {
    let auth_no = map_auth_error(AsyncImapError::No("invalid credentials".into()));
    assert!(matches!(auth_no, MailError::Rejected { .. }));
    assert_eq!(auth_no.class(), FailureClass::Settled);
    assert!(!auth_no.is_retryable());

    let lost = map_imap_error("uid_fetch", AsyncImapError::ConnectionLost);
    assert!(matches!(lost, MailError::Interrupted { .. }));
    assert_eq!(lost.class(), FailureClass::Indeterminate);
    assert!(lost.is_retryable());

    let io_reset = map_imap_error(
        "uid_fetch",
        AsyncImapError::Io(io::Error::new(io::ErrorKind::ConnectionReset, "reset")),
    );
    assert!(matches!(io_reset, MailError::Interrupted { .. }));
    assert!(io_reset.is_retryable());

    let bad = map_imap_error("select", AsyncImapError::Bad("syntax".into()));
    assert!(matches!(bad, MailError::InvalidRequest { .. }));
    assert_eq!(bad.class(), FailureClass::Settled);
}

#[tokio::test]
async fn imap_fake_supports_sync_uidvalidity_flags_move_delete_and_idle() {
    let fake = ImapFake::new();
    fake.create_mailbox("INBOX", 100);
    fake.create_mailbox("Archive", 200);
    let uid1 = fake.inject_message("INBOX", sample_raw_mail("First", "hello 1"), &[]);
    let uid2 = fake.inject_message("INBOX", sample_raw_mail("Second", "hello 2"), &[]);

    let client = ImapClient::fake(&fake);
    assert!(client.is_fake());

    let boxes = client.list_mailboxes("", "*").await.unwrap();
    assert_eq!(boxes.len(), 2);

    let batch = client
        .fetch_since_uid("INBOX", ImapUidCursor::initial())
        .await
        .unwrap();
    assert_eq!(batch.status.uid_validity, Some(100));
    assert_eq!(batch.messages.len(), 2);
    assert_eq!(batch.next_cursor, ImapUidCursor::new(Some(100), uid2));
    assert!(!batch.has_more);

    client.set_seen("INBOX", uid1, true).await.unwrap();
    let unseen = client.search("INBOX", "UNSEEN").await.unwrap();
    assert_eq!(unseen, vec![uid2]);

    client.move_uid("INBOX", uid1, "Archive").await.unwrap();
    assert_eq!(fake.mailbox_messages("Archive").len(), 1);
    client.delete_uid("INBOX", uid2).await.unwrap();
    assert!(fake.mailbox_messages("INBOX").is_empty());

    fake.bump_uid_validity("INBOX", 101);
    let err = client
        .fetch_since_uid("INBOX", batch.next_cursor)
        .await
        .unwrap_err();
    assert!(is_uid_validity_changed(&err), "{err}");
    assert_eq!(err.class(), FailureClass::Settled);

    let cancel = ImapIdleCancel::new();
    let cancel_trigger = cancel.clone();
    // 消费掉先前 inject_message 产生的两条 IDLE 事件
    let _ = client
        .idle("INBOX", Some(Duration::from_millis(50)), None)
        .await
        .unwrap();
    let _ = client
        .idle("INBOX", Some(Duration::from_millis(50)), None)
        .await
        .unwrap();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel_trigger.cancel();
    });
    let ev = client
        .idle("INBOX", Some(Duration::from_secs(2)), Some(cancel))
        .await
        .unwrap();
    assert_eq!(ev, ImapIdleEvent::Cancelled);

    fake.fail_next(MailError::Unavailable {
        reason: "injected outage".into(),
    });
    let injected = client.noop().await.unwrap_err();
    assert!(injected.is_retryable());

    let cfg = ImapConfig {
        max_message_bytes: 32,
        ..ImapConfig::default()
    };
    let strict_client = ImapClient::from_fake(fake.clone(), &cfg).unwrap();
    let big_uid = fake.inject_message("INBOX", sample_raw_mail("Big", &"x".repeat(128)), &[]);
    let too_big = strict_client.fetch_uid("INBOX", big_uid).await.unwrap_err();
    assert!(matches!(too_big, MailError::InvalidRequest { .. }));
    assert!(too_big.to_string().contains("max_message_bytes"));

    let _auth_check = MailAuth::password("u", SecretString::from("p"));
}

use super::codec::{classify_server_error, encode_base64};
use super::*;
use crate::mail::{MailAuth, MailError, MailTlsMode};
use kxed_core::{CallFailure, ConfigLoader, FailureClass, SecretString};
use serde_json::json;
use std::collections::HashSet;

#[test]
fn pop3_config_defaults_and_auth_validation() {
    let repo = ConfigLoader::testing().load().unwrap();
    let cfg = repo.config::<Pop3Config>().unwrap();
    assert_eq!(cfg.host, "127.0.0.1");
    assert_eq!(cfg.port, 995);
    assert_eq!(cfg.tls_mode, MailTlsMode::Implicit);
    assert!(!cfg.allow_insecure_plaintext);
    assert!(cfg.mail_auth().is_none());

    let oauth_repo = ConfigLoader::testing()
        .with_override("mail.pop3.host", json!("pop.example.com"))
        .unwrap()
        .with_override("mail.pop3.username", json!("ada@example.com"))
        .unwrap()
        .with_override("mail.pop3.oauth2_token", json!("ya29.tok-secret"))
        .unwrap()
        .load()
        .unwrap();
    let oauth_cfg = oauth_repo.config::<Pop3Config>().unwrap();
    assert!(matches!(oauth_cfg.mail_auth(), MailAuth::OAuth2 { .. }));
    assert!(!format!("{oauth_cfg:?}").contains("ya29.tok-secret"));

    let both_err = ConfigLoader::testing()
        .with_override("mail.pop3.username", json!("ada@example.com"))
        .unwrap()
        .with_override("mail.pop3.password", json!("p1"))
        .unwrap()
        .with_override("mail.pop3.oauth2_token", json!("t1"))
        .unwrap()
        .load()
        .unwrap()
        .config::<Pop3Config>()
        .unwrap_err();
    assert!(both_err.to_string().contains("oauth2_token"), "{both_err}");
}

#[test]
fn pop3_account_enforces_non_loopback_plaintext_guard() {
    let remote_plain =
        Pop3AccountConfig::new("pop.example.com", 110).with_tls_mode(MailTlsMode::None);
    let err = remote_plain.validate().unwrap_err();
    assert!(err.is_permanent());
    assert!(err.to_string().contains("allow_insecure_plaintext"));

    assert!(
        remote_plain
            .with_allow_insecure_plaintext(true)
            .validate()
            .is_ok()
    );
    assert!(
        Pop3AccountConfig::new("127.0.0.1", 110)
            .with_tls_mode(MailTlsMode::None)
            .validate()
            .is_ok()
    );
}

#[test]
fn base64_and_server_error_classification() {
    assert_eq!(encode_base64(b""), "");
    assert_eq!(encode_base64(b"f"), "Zg==");
    assert_eq!(encode_base64(b"fo"), "Zm8=");
    assert_eq!(encode_base64(b"foo"), "Zm9v");
    let auth = MailAuth::oauth2("ada@example.com", SecretString::from("tok123"));
    let sasl = auth.xoauth2_sasl_bytes().unwrap();
    assert_eq!(
        encode_base64(&sasl),
        "dXNlcj1hZGFAZXhhbXBsZS5jb20BYXV0aD1CZWFyZXIgdG9rMTIzAQE="
    );

    let temp = classify_server_error("-ERR [IN-USE] mailbox locked".to_owned());
    assert!(temp.is_retryable());
    assert_eq!(temp.class(), FailureClass::NotExecuted);

    let perm = classify_server_error("-ERR authentication failed".to_owned());
    assert!(perm.is_permanent());
    assert_eq!(perm.class(), FailureClass::Settled);
}

#[tokio::test]
async fn pop3_fake_supports_stat_uidl_list_top_retr_dele_rset_quit_and_errors() {
    let fake = Pop3Fake::new();
    fake.push_simple(
        "uid-1",
        "a@example.com",
        "b@example.com",
        "First",
        "line1\r\nline2\r\nline3",
    )
    .push_simple(
        "uid-2",
        "c@example.com",
        "b@example.com",
        "Second",
        "hello world",
    );

    let client = Pop3Client::fake(&fake);
    client.noop().await.unwrap();
    let stat = client.stat().await.unwrap();
    assert_eq!(stat.message_count, 2);
    assert!(stat.total_bytes > 0);

    let uidls = client.uidl().await.unwrap();
    assert_eq!(uidls.len(), 2);
    assert_eq!(client.uidl_one(2).await.unwrap().uid, "uid-2");

    let top = client.top(1, 1).await.unwrap();
    let top_text = String::from_utf8_lossy(&top);
    assert!(top_text.contains("Subject: First"));
    assert!(top_text.contains("line1"));
    assert!(!top_text.contains("line2"));

    let mut seen = HashSet::new();
    seen.insert("uid-1".to_owned());
    let fetched = client.fetch_new_since(&seen).await.unwrap();
    assert_eq!(fetched.len(), 1);
    assert_eq!(fetched[0].uid, "uid-2");
    assert_eq!(fetched[0].mail.subject.as_deref(), Some("Second"));

    client.delete(1).await.unwrap();
    assert_eq!(fake.pending_delete_count(), 1);
    client.reset().await.unwrap();
    assert_eq!(fake.pending_delete_count(), 0);

    client.delete(1).await.unwrap();
    client.quit().await.unwrap();
    assert_eq!(fake.remaining_uids(), vec!["uid-2".to_owned()]);

    fake.fail_next(MailError::Interrupted {
        reason: "simulated drop".to_owned(),
    });
    let err = client.noop().await.unwrap_err();
    assert!(err.is_retryable());
}

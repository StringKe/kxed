use kxed_core::{ConfigLoader, ExposeSecret, SecretString};
use kxed_plugins::mail::{
    MailAccountConfig, MailAddress, MailAuth, MailAuthMechanism, MailConfig, MailMessage,
    MailTlsMode, Mailer,
};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

async fn spawn_mock_smtp_server(
    expected_auth_prefix: &'static str,
) -> (u16, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (reader, mut writer) = stream.into_split();
        let mut lines = BufReader::new(reader).lines();
        let mut transcript = Vec::new();
        writer
            .write_all(b"220 mock.local ESMTP Ready\r\n")
            .await
            .unwrap();
        while let Ok(Some(line)) = lines.next_line().await {
            transcript.push(line.clone());
            let upper = line.to_ascii_uppercase();
            if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                writer
                    .write_all(b"250-mock.local\r\n250 AUTH PLAIN LOGIN XOAUTH2\r\n")
                    .await
                    .unwrap();
            } else if upper.starts_with("AUTH ") {
                if line.starts_with(expected_auth_prefix) {
                    writer
                        .write_all(b"235 2.7.0 Authentication successful\r\n")
                        .await
                        .unwrap();
                } else {
                    writer
                        .write_all(b"535 5.7.8 Authentication credentials invalid\r\n")
                        .await
                        .unwrap();
                }
            } else if upper.starts_with("MAIL FROM:") || upper.starts_with("RCPT TO:") {
                writer.write_all(b"250 2.1.0 Ok\r\n").await.unwrap();
            } else if upper == "DATA" {
                writer
                    .write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                    .await
                    .unwrap();
                while let Ok(Some(data_line)) = lines.next_line().await {
                    if data_line == "." {
                        break;
                    }
                }
                writer.write_all(b"250 2.0.0 Queued\r\n").await.unwrap();
            } else if upper == "NOOP" {
                writer.write_all(b"250 2.0.0 Ok\r\n").await.unwrap();
            } else if upper == "QUIT" {
                writer.write_all(b"221 2.0.0 Bye\r\n").await.unwrap();
                break;
            }
        }
        transcript
    });
    (port, handle)
}

#[test]
fn mail_config_supports_xoauth2_and_rejects_mismatched_credentials() {
    let repo = ConfigLoader::testing()
        .with_override("mail.smtp.smtp_host", json!("smtp.example.com"))
        .unwrap()
        .with_override("mail.smtp.auth_mechanism", json!("xoauth2"))
        .unwrap()
        .with_override("mail.smtp.username", json!("bot@example.com"))
        .unwrap()
        .with_override("mail.smtp.oauth2_access_token", json!("ya29.secret-token"))
        .unwrap()
        .load()
        .unwrap();
    let cfg = repo.config::<MailConfig>().unwrap();
    assert_eq!(cfg.auth_mechanism, MailAuthMechanism::Xoauth2);
    assert_eq!(
        cfg.oauth2_access_token.as_ref().unwrap().expose_secret(),
        "ya29.secret-token"
    );
    let debug = format!("{cfg:?}");
    assert!(!debug.contains("ya29.secret-token"), "{debug}");
    assert!(matches!(cfg.mail_auth(), MailAuth::OAuth2 { .. }));

    let mixed = ConfigLoader::testing()
        .with_override("mail.smtp.auth_mechanism", json!("xoauth2"))
        .unwrap()
        .with_override("mail.smtp.username", json!("bot@example.com"))
        .unwrap()
        .with_override("mail.smtp.password", json!("legacy-pass"))
        .unwrap()
        .load()
        .unwrap()
        .config::<MailConfig>()
        .unwrap_err();
    assert!(mixed.to_string().contains("xoauth2"), "{mixed}");
    assert!(!mixed.to_string().contains("legacy-pass"), "{mixed}");

    let stray_token = ConfigLoader::testing()
        .with_override("mail.smtp.oauth2_access_token", json!("stray-tok"))
        .unwrap()
        .load()
        .unwrap()
        .config::<MailConfig>()
        .unwrap_err();
    assert!(
        stray_token.to_string().contains("oauth2_access_token"),
        "{stray_token}"
    );
    assert!(
        !stray_token.to_string().contains("stray-tok"),
        "{stray_token}"
    );
}

#[tokio::test]
async fn mailer_connect_supports_dynamic_multi_account_password_and_xoauth2() {
    let (pass_port, pass_server) = spawn_mock_smtp_server("AUTH PLAIN ").await;
    let (oauth_port, oauth_server) = spawn_mock_smtp_server("AUTH XOAUTH2 ").await;

    let pass_account = MailAccountConfig::new("127.0.0.1", pass_port)
        .with_tls_mode(MailTlsMode::None)
        .with_auth(MailAuth::password(
            "acct1@example.com",
            SecretString::from("pass-1"),
        ))
        .with_from(MailAddress::new("acct1@example.com").unwrap());

    let oauth_account = MailAccountConfig::new("127.0.0.1", oauth_port)
        .with_tls_mode(MailTlsMode::None)
        .with_auth(MailAuth::oauth2(
            "acct2@example.com",
            SecretString::from("ya29.dynamic-token"),
        ))
        .with_from(MailAddress::new("acct2@example.com").unwrap());

    let mailer_pass = Mailer::connect(&pass_account).unwrap();
    let mailer_oauth = Mailer::connect(&oauth_account).unwrap();

    let receipt1 = mailer_pass
        .send(
            MailMessage::new()
                .to("rcpt1@example.com")
                .subject("Password Account")
                .text("hello 1"),
        )
        .await
        .unwrap();
    assert_eq!(receipt1.recipient_count(), 1);

    let receipt2 = mailer_oauth
        .send(
            MailMessage::new()
                .to("rcpt2@example.com")
                .subject("OAuth2 Account")
                .text("hello 2"),
        )
        .await
        .unwrap();
    assert_eq!(receipt2.recipient_count(), 1);

    mailer_pass.shutdown().await;
    mailer_oauth.shutdown().await;

    let pass_log = pass_server.await.unwrap();
    let oauth_log = oauth_server.await.unwrap();
    assert!(pass_log.iter().any(|l| l.starts_with("AUTH PLAIN ")));
    assert!(oauth_log.iter().any(|l| l.starts_with("AUTH XOAUTH2 ")));
}

#[test]
fn mailer_connect_enforces_tls_guard_on_remote_plaintext() {
    let account = MailAccountConfig::new("smtp.example.com", 587).with_tls_mode(MailTlsMode::None);
    let err = Mailer::connect(&account).unwrap_err();
    assert!(
        err.to_string().contains("allow_insecure_plaintext"),
        "{err}"
    );
}

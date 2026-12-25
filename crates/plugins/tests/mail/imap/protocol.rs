use crate::mock_server::{IdlePushPoint, MockImapServer, MockTlsMode};
use crate::tls_fixture::client_tls_config;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, SecretString};
use kxed_plugins::mail::imap::{
    ImapAccountConfig, ImapClient, ImapFake, ImapIdleCancel, ImapIdleEvent, ImapUidCursor,
};
use kxed_plugins::mail::{AppCtxMail, MailAuth, MailPlugin, MailTlsMode};
use std::time::Duration;

fn utf8_mime_with_attachment() -> Vec<u8> {
    concat!(
        "From: 财务部 <finance@example.com>\r\n",
        "To: Ada <ada@example.com>\r\n",
        "Subject: =?UTF-8?B?5pyI5bqm5a+56LSm5Y2V?=\r\n",
        "Message-ID: <inv-001@example.com>\r\n",
        "MIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=\"bnd-1\"\r\n\r\n",
        "--bnd-1\r\n",
        "Content-Type: text/plain; charset=utf-8\r\n\r\n",
        "请查收本月对账单附件。\r\n",
        "--bnd-1\r\n",
        "Content-Type: text/plain; name=\"report.txt\"\r\n",
        "Content-Disposition: attachment; filename=\"report.txt\"\r\n",
        "Content-Transfer-Encoding: base64\r\n\r\n",
        "cmVwb3J0LWRhdGE=\r\n",
        "--bnd-1--\r\n"
    )
    .as_bytes()
    .to_vec()
}

fn gb18030_chinese_mail() -> Vec<u8> {
    let mut raw = b"From: hr@example.com\r\nTo: ada@example.com\r\nSubject: GB18030 Notice\r\nContent-Type: text/plain; charset=gb18030\r\n\r\n".to_vec();
    // "你好世界" in GB18030: C4 E3 BA C3 CA C0 BD E7
    raw.extend_from_slice(&[0xC4, 0xE3, 0xBA, 0xC3, 0xCA, 0xC0, 0xBD, 0xE7]);
    raw
}

#[tokio::test]
async fn imaps_login_list_select_incremental_fetch_chinese_and_attachments() {
    let server = MockImapServer::start(MockTlsMode::Implicit).await;
    let uid1 = server.inject_message("INBOX", utf8_mime_with_attachment(), &[]);
    let uid2 = server.inject_message("INBOX", gb18030_chinese_mail(), &[]);

    let account = ImapAccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::Implicit)
        .with_tls_config(client_tls_config())
        .with_auth(MailAuth::password(
            "ada@example.com",
            SecretString::from("s3cr3t"),
        ))
        .with_max_fetch_batch(1);
    let client = ImapClient::connect(&account).unwrap();

    let boxes = client.list_mailboxes("", "*").await.unwrap();
    assert!(boxes.iter().any(|b| b.name == "INBOX"));
    assert!(boxes.iter().any(|b| b.name == "Archive"));

    let status = client.examine_mailbox("INBOX").await.unwrap();
    assert_eq!(status.uid_validity, Some(10));
    assert_eq!(status.exists, 2);

    let batch1 = client
        .fetch_since_uid("INBOX", ImapUidCursor::initial())
        .await
        .unwrap();
    assert_eq!(batch1.messages.len(), 1);
    assert!(batch1.has_more);
    assert_eq!(batch1.messages[0].uid, uid1);
    assert_eq!(
        batch1.messages[0].mail.subject.as_deref(),
        Some("月度对账单")
    );
    assert!(
        batch1.messages[0]
            .mail
            .text_body
            .as_deref()
            .unwrap()
            .contains("请查收本月对账单附件")
    );
    assert_eq!(batch1.messages[0].mail.attachments.len(), 1);
    assert_eq!(
        batch1.messages[0].mail.attachments[0].filename.as_deref(),
        Some("report.txt")
    );
    assert_eq!(
        batch1.messages[0].mail.attachments[0].data.as_ref(),
        b"report-data"
    );

    let batch2 = client
        .fetch_since_uid("INBOX", batch1.next_cursor)
        .await
        .unwrap();
    assert_eq!(batch2.messages.len(), 1);
    assert!(!batch2.has_more);
    assert_eq!(batch2.messages[0].uid, uid2);
    assert_eq!(
        batch2.messages[0].mail.text_body.as_deref(),
        Some("你好世界")
    );
}

#[tokio::test]
async fn starttls_xoauth2_search_flags_move_delete_and_noop() {
    let server = MockImapServer::start(MockTlsMode::StartTls).await;
    let uid1 = server.inject_message("INBOX", utf8_mime_with_attachment(), &[]);
    let uid2 = server.inject_message("INBOX", gb18030_chinese_mail(), &[]);

    let account = ImapAccountConfig::new("localhost", server.port)
        .with_tls_mode(MailTlsMode::StartTls)
        .with_tls_config(client_tls_config())
        .with_auth(MailAuth::oauth2(
            "ada@example.com",
            SecretString::from("tok_valid"),
        ));
    let client = ImapClient::connect(&account).unwrap();

    client.noop().await.unwrap();
    assert_eq!(
        client.search("INBOX", "UNSEEN").await.unwrap(),
        vec![uid1, uid2]
    );

    client.set_seen("INBOX", uid1, true).await.unwrap();
    client
        .add_flags("INBOX", uid1, &["\\Flagged"])
        .await
        .unwrap();
    assert_eq!(client.search("INBOX", "UNSEEN").await.unwrap(), vec![uid2]);

    let fetched = client.fetch_uid("INBOX", uid1).await.unwrap();
    assert!(fetched.flags.iter().any(|f| f == "\\Seen"));
    assert!(fetched.flags.iter().any(|f| f == "\\Flagged"));

    client
        .remove_flags("INBOX", uid1, &["\\Flagged"])
        .await
        .unwrap();
    client.move_uid("INBOX", uid1, "Archive").await.unwrap();
    assert_eq!(server.mailbox_uids("Archive").len(), 1);
    assert_eq!(server.mailbox_uids("INBOX"), vec![uid2]);

    client.delete_uid("INBOX", uid2).await.unwrap();
    assert!(server.mailbox_uids("INBOX").is_empty());
}

#[tokio::test]
async fn idle_receives_realtime_push_and_supports_cancel_and_timeout() {
    let server = MockImapServer::start(MockTlsMode::Implicit).await;
    let account = ImapAccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::Implicit)
        .with_tls_config(client_tls_config())
        .with_auth(MailAuth::password(
            "ada@example.com",
            SecretString::from("s3cr3t"),
        ));
    let client = ImapClient::connect(&account).unwrap();

    let idle_task = tokio::spawn({
        let client = client.clone();
        async move {
            client
                .idle("INBOX", Some(Duration::from_secs(5)), None)
                .await
        }
    });
    server.wait_until_idling().await;
    server.inject_message("INBOX", gb18030_chinese_mail(), &[]);
    let event = idle_task.await.unwrap().unwrap();
    assert!(matches!(
        event,
        ImapIdleEvent::MailboxChanged {
            exists: Some(1),
            ..
        }
    ));

    let cancel = ImapIdleCancel::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        trigger.cancel();
    });
    let cancelled = client
        .idle("INBOX", Some(Duration::from_secs(5)), Some(cancel))
        .await
        .unwrap();
    assert_eq!(cancelled, ImapIdleEvent::Cancelled);

    let timed_out = client
        .idle("INBOX", Some(Duration::from_millis(80)), None)
        .await
        .unwrap();
    assert_eq!(timed_out, ImapIdleEvent::Timeout);
}

#[tokio::test]
async fn idle_reports_mail_pushed_outside_the_listening_window() {
    for (at, window) in [
        (IdlePushPoint::BeforeContinuation, Duration::from_secs(5)),
        (IdlePushPoint::BeforeDoneOk, Duration::from_millis(50)),
    ] {
        let server = MockImapServer::start(MockTlsMode::Implicit).await;
        server.push_during_next_idle(at, gb18030_chinese_mail());
        let account = ImapAccountConfig::new("127.0.0.1", server.port)
            .with_tls_mode(MailTlsMode::Implicit)
            .with_tls_config(client_tls_config())
            .with_auth(MailAuth::password(
                "ada@example.com",
                SecretString::from("s3cr3t"),
            ));
        let client = ImapClient::connect(&account).unwrap();
        let event = client.idle("INBOX", Some(window), None).await.unwrap();
        assert_eq!(
            event,
            ImapIdleEvent::MailboxChanged {
                exists: Some(1),
                recent: None,
                expunged: None,
                raw: None,
            },
            "{at:?}"
        );
    }
}

#[tokio::test]
async fn idle_window_shorter_than_connecting_still_ends_in_timeout() {
    let server = MockImapServer::start(MockTlsMode::Implicit).await;
    server.delay_greeting(Duration::from_millis(200));
    let account = ImapAccountConfig::new("127.0.0.1", server.port)
        .with_tls_mode(MailTlsMode::Implicit)
        .with_tls_config(client_tls_config())
        .with_auth(MailAuth::password(
            "ada@example.com",
            SecretString::from("s3cr3t"),
        ));
    let client = ImapClient::connect(&account).unwrap();
    let event = client
        .idle("INBOX", Some(Duration::from_millis(50)), None)
        .await
        .unwrap();
    assert_eq!(event, ImapIdleEvent::Timeout);
}

#[tokio::test]
async fn plugin_registers_app_ctx_imap_with_fake_and_startup_verify() {
    let fake = ImapFake::new();
    fake.inject_message("INBOX", utf8_mime_with_attachment(), &[]);
    let mut running = PluginHarness::new()
        .plugin(
            MailPlugin::new()
                .with_imap_fake(fake)
                .with_imap_verify_on_startup(true),
        )
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let client = ctx.imap().unwrap();
    assert!(client.is_fake());
    let status = client.select_mailbox("INBOX").await.unwrap();
    assert_eq!(status.exists, 1);
    running.shutdown().await.unwrap();

    let server = MockImapServer::start(MockTlsMode::Plain).await;
    let mut live = PluginHarness::new()
        .config_override("mail.imap.host", "127.0.0.1")
        .config_override("mail.imap.port", server.port)
        .config_override("mail.imap.tls_mode", "none")
        .config_override("mail.imap.username", "ada@example.com")
        .config_override("mail.imap.password", "s3cr3t")
        .config_override("mail.imap.verify_on_startup", true)
        .plugin(MailPlugin::new())
        .boot()
        .await
        .unwrap();
    let live_ctx = AppCtx::new(live.app_state());
    live_ctx.imap().unwrap().noop().await.unwrap();
    live.shutdown().await.unwrap();
}

//! `mail` 叠加 `object-store` 与 `templates` 时的流式附件拉取与 MiniJinja HTML 模板渲染集成测试。

use kxed_core::command::CommandProcess;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, CallFailure, FailureClass, GuardName, Uid};
use kxed_plugins::mail::{
    AppCtxMail, MailAttachment, MailError, MailFake, MailMessage, MailPlugin,
};
use kxed_plugins::notify::{
    Channels, Notification, NotifyPlugin, NotifyRelay, NotifyStore, Recipient, SmtpChannel,
    SmtpChannelAttachment, SmtpChannelMessage,
};
use kxed_plugins::object_store::{AppCtxObjectStore, ObjectPath, ObjectStorePlugin};
use kxed_plugins::seaorm::sea_orm::sea_query::{Alias, DynIden, IntoIden};
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
use kxed_plugins::templates::TemplatesPlugin;
use serde_json::{json, Value};
use std::sync::Arc;

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
    }

    fn migration_table_name() -> DynIden {
        Alias::new("kxed_mail_extras_migrations").into_iden()
    }
}

#[derive(Clone)]
struct NoopPush;

impl UserPush for NoopPush {
    fn push(&self, _state: &AppState, _uid: Uid, _notice: UserNotice) -> UserPushFuture {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn refresh_inbox(&self, _state: &AppState, _uid: Uid, _id: &str) -> InboxRefreshFuture {
        Box::pin(std::future::ready(()))
    }
}

struct ReportEmail {
    to: String,
    disk: Option<String>,
    key: String,
    template: String,
}

impl Notification for ReportEmail {
    const NAME: &'static str = "report_ready";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().custom("email")
    }

    fn to_database(&self) -> Value {
        json!({ "key": self.key })
    }

    fn to_channel(&self, _channel: &str) -> Value {
        SmtpChannelMessage::new(&self.to, "Monthly Report Ready")
            .text("Fallback plain text")
            .template(&self.template, json!({ "name": "<Ada>" }))
            .attachment(SmtpChannelAttachment::object_store(
                self.disk.clone(),
                &self.key,
                "report.csv",
                "text/csv",
            ))
            .to_value()
    }
}

#[tokio::test]
async fn object_store_attachment_and_template_rendering_work_through_mailer_and_smtp_channel() {
    let dir = tempfile::tempdir().unwrap();
    let template_dir = dir.path().join("templates");
    std::fs::create_dir_all(&template_dir).unwrap();
    std::fs::write(
        template_dir.join("report.html"),
        "<h1>Hello {{ name }}</h1><p>Report attached.</p>",
    )
    .unwrap();
    let db_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("extras.db").display()
    );

    let fake = MailFake::new();
    let mut running = PluginHarness::new()
        .config_override("database.url", db_url.as_str())
        .config_override("templates.dir", template_dir.to_string_lossy().as_ref())
        .config_override("mail.smtp.from_address", "reports@example.com")
        .config_override("mail.smtp.max_attachment_bytes", 131_072)
        .config_override("object_store.disks.reports.prefix", "exports")
        .state(CommandProcess)
        .state(InstalledUserPush::new(Arc::new(NoopPush)))
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("kxed-mail-extras")))
        .plugin(ObjectStorePlugin::memory())
        .plugin(TemplatesPlugin::new())
        .plugin(MailPlugin::fake(fake.clone()))
        .plugin(NotifyPlugin::new().with_channel("email", SmtpChannel::new()))
        .boot()
        .await
        .unwrap();
    running
        .require_state::<SeaOrmMigrations>()
        .unwrap()
        .up(None)
        .await
        .unwrap();

    let state = running.app_state();
    let ctx = AppCtx::new(state.clone());

    // 写入 64 KiB 报表到具名 disk（远大于 Outbox 16 KiB JSON 上限），Outbox 仅存轻量对象键引用。
    let big_csv = vec![b'a'; 64 * 1024];
    ctx.object_store_of("reports")
        .unwrap()
        .put(&ObjectPath::from("2026/monthly.csv"), big_csv.clone())
        .await
        .unwrap();

    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let recipient = Recipient::user_of(GuardName::new("user").unwrap(), "9");
    store
        .notify(
            &recipient,
            ReportEmail {
                to: "finance@example.com".to_owned(),
                disk: Some("reports".to_owned()),
                key: "2026/monthly.csv".to_owned(),
                template: "report.html".to_owned(),
            },
        )
        .await
        .unwrap();
    let report = relay.run_once(&state).await.unwrap();
    assert_eq!((report.delivered, report.dead_lettered), (1, 0));

    fake.assert_sent_count(1);
    let sent = &fake.sent()[0];
    assert_eq!(
        sent.html(),
        Some("<h1>Hello &lt;Ada&gt;</h1><p>Report attached.</p>")
    );
    assert_eq!(sent.attachments().len(), 1);
    assert_eq!(sent.attachments()[0].filename(), "report.csv");
    assert_eq!(sent.attachments()[0].bytes(), big_csv.as_slice());

    // 直接通过 Mailer 验证缺失对象与超出 max_attachment_bytes 的拦截行为。
    let mailer = ctx.mailer().unwrap();
    let missing = MailMessage::new()
        .to("finance@example.com")
        .subject("Missing")
        .text("body")
        .attachment(MailAttachment::from_object_store(
            None,
            "absent/file.pdf",
            "file.pdf",
            "application/pdf",
        ));
    let err = mailer.send(missing).await.unwrap_err();
    assert!(matches!(err, MailError::AttachmentNotFound { .. }), "{err}");
    assert_eq!(err.code(), "mail_attachment_not_found");
    assert_eq!(err.class(), FailureClass::Settled);

    let oversize = vec![b'z'; 140_000];
    ctx.object_store()
        .unwrap()
        .put(&ObjectPath::from("oversize.bin"), oversize)
        .await
        .unwrap();
    let too_large = MailMessage::new()
        .to("finance@example.com")
        .subject("Oversize")
        .html_template("report.html", json!({ "name": "Ops" }))
        .attachment(MailAttachment::from_object_store(
            None,
            "oversize.bin",
            "oversize.bin",
            "application/octet-stream",
        ));
    let err = mailer.send(too_large).await.unwrap_err();
    assert_eq!(err.code(), "mail_invalid_request");
    assert_eq!(err.class(), FailureClass::Settled);

    running.shutdown().await.unwrap();
}

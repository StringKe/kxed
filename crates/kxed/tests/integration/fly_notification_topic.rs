//! 登记了 `App::channel` 规则表的应用里，Fly 通知中心的 topic 只对本人放行：开了通知中心的 Panel 页面 mount 不被拒，
//! 别人订阅被拒；只选 `database` 通道的通知提交后，收件人打开着的页面收到刷新。

use kxed::app::AppCtxAccess as _;
use kxed::net::Uid;
use kxed::plugins::livecell::fly::{Panel, PanelAccess, PanelNotificationSource};
use kxed::plugins::livecell::{
    EventCtx, Html, LiveComponent, LiveResult, LivecellPlugin, MountCtx, RenderCtx, TopicMessage,
    Viewer,
};
use kxed::plugins::notify::{
    AppCtxNotify as _, Channels, Notification, NotifyPlugin, NotifyStore, Recipient,
};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed::plugins::seaorm::{async_trait, MigrationLock, SeaOrmPlugin};
use kxed::App;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
    }
}

struct Shipped;

impl Notification for Shipped {
    const NAME: &'static str = "order_shipped";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database()
    }

    fn to_database(&self) -> Value {
        json!({ "title": "Order shipped" })
    }
}

struct Open;

impl PanelAccess for Open {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

/// 订阅地址里那个人的通知 topic，收到一次刷新记一次。
struct Inbox(Arc<AtomicUsize>);

impl LiveComponent for Inbox {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let owner = ctx.param("owner").unwrap_or_default().to_owned();
        ctx.subscribe(format!("private:kxed.notifications.user:{owner}"));
        Ok(())
    }

    async fn info(&mut self, _: &TopicMessage, _: &mut EventCtx<'_>) -> LiveResult {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text("inbox")
    }
}

struct Work;

impl LiveComponent for Work {
    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text("work")
    }
}

fn user(subject: &str) -> Viewer {
    Viewer::authenticated(subject).with_guard("user")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_notification_topic_admits_its_owner_and_database_notifications_refresh_it() {
    let directory = tempfile::tempdir().expect("tempdir");
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("app.db").display()
    );
    let refreshed = Arc::new(AtomicUsize::new(0));
    let counter = refreshed.clone();
    let livecell = LivecellPlugin::new()
        .page("/inbox/{owner}", move || Inbox(counter.clone()))
        .expect("inbox page");
    let runtime = livecell.runtime();
    let config = crate::ephemeral::config()
        .with_override("database.url", url.as_str())
        .expect("override");
    let running = App::new()
        .config(config)
        .channel("news", |_, _| async { Ok(true) })
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations")))
        .plugin(NotifyPlugin::new())
        .plugin(livecell)
        .start()
        .await
        .expect("start");
    let source = running
        .state::<Arc<dyn PanelNotificationSource>>()
        .expect("published notification source");
    Panel::new("admin", "/admin", Arc::new(Open))
        .database_notifications((*source).clone())
        .page("work", "Workbench", || Work)
        .register(&runtime)
        .expect("panel");

    let panel = runtime.mount("/admin/work", None, user("alice")).await;
    let panel = panel.expect("the notification center does not deny the page");
    assert!(
        !panel
            .html
            .__rendered()
            .to_string()
            .contains("data-status=\"403\""),
        "the panel page renders"
    );
    let foreign = runtime.mount("/inbox/alice", None, user("bob")).await;
    assert!(foreign.is_err(), "bob cannot subscribe to alice's inbox");
    let anonymous = runtime
        .mount("/inbox/alice", None, Viewer::anonymous())
        .await;
    assert!(anonymous.is_err(), "an anonymous viewer has no inbox");
    runtime
        .mount("/inbox/alice", None, user("alice"))
        .await
        .expect("alice subscribes to her own inbox");

    running
        .app()
        .notify(Uid::of("user", "alice"), Shipped)
        .await
        .expect("notify alice");
    tokio::time::timeout(EVENT_LIMIT, async {
        while refreshed.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the open page is refreshed after a database-only notification");
    running.shutdown().await.expect("shutdown");
}

/// 应用自己登记了覆盖通知 topic 的模式时照常启动，判定用应用的规则。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_application_rule_for_the_notification_topic_takes_precedence() {
    application_rule_denies_the_inbox("private:kxed.notifications.{*who}").await;
}

/// 比通知 topic 更宽的 catch-all 同样优先，Fly 的规则不因静态前缀更长而胜出。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wider_application_catch_all_takes_precedence() {
    application_rule_denies_the_inbox("{*topic}").await;
}

async fn application_rule_denies_the_inbox(pattern: &str) {
    let directory = tempfile::tempdir().expect("tempdir");
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("app.db").display()
    );
    let livecell = LivecellPlugin::new()
        .page("/inbox/{owner}", || Inbox(Arc::default()))
        .expect("inbox page");
    let runtime = livecell.runtime();
    let config = crate::ephemeral::config()
        .with_override("database.url", url.as_str())
        .expect("override");
    let running = App::new()
        .config(config)
        .channel(pattern, |_, _| async { Ok(false) })
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations")))
        .plugin(NotifyPlugin::new())
        .plugin(livecell)
        .start()
        .await
        .expect("an overlapping application rule does not fail the start");
    let own = runtime.mount("/inbox/alice", None, user("alice")).await;
    assert!(own.is_err(), "the application rule denies every inbox");
    running.shutdown().await.expect("shutdown");
}

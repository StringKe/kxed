#![cfg(all(
    feature = "testing",
    feature = "livecell-fly",
    feature = "notify",
    feature = "seaorm-sqlite",
    feature = "seaorm-migration"
))]
//! 应用 start 之后 AppState 里有 `Arc<dyn PanelNotificationSource>`，它按可信 viewer 读写 `NotifyPlugin` 的站内信：
//! 未读数、分页、逐条与全部标为已读都只碰 viewer 自己的那一份，别人的通知读不到也标不了。

use kxed::net::Uid;
use kxed::plugins::livecell::fly::{PanelNotificationSource, ResourceErrorKind};
use kxed::plugins::livecell::{Text, Viewer};
use kxed::plugins::notify::{Channels, Notification, NotifyPlugin, NotifyStore, Recipient};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin, async_trait};
use kxed::prelude::*;
use kxed::testing::{TestApp, config};
use serde_json::{Value, json};
use std::sync::Arc;

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
    }
}

struct Shipped {
    order: u64,
}

impl Notification for Shipped {
    const NAME: &'static str = "order_shipped";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().database()
    }

    fn to_database(&self) -> Value {
        json!({ "title": format!("Order {} shipped", self.order), "url": format!("/orders/{}", self.order) })
    }
}

fn viewer(subject: &str) -> Viewer {
    Viewer::authenticated(subject).with_guard("user")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_published_source_reads_and_marks_only_the_viewers_inbox() {
    let directory = tempfile::tempdir().expect("tempdir");
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("app.db").display()
    );
    let loader = config()
        .with_override("database.url", url.as_str())
        .expect("override");
    let app = App::new()
        .config(loader)
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations")))
        .plugin(NotifyPlugin::new());
    let app = TestApp::start(app).await.expect("start");
    let ctx = app.app();
    let alice = Uid::of("user", "alice");
    for order in [1, 2, 3] {
        ctx.notify(&alice, Shipped { order })
            .await
            .expect("notify alice");
    }
    let foreign = ctx
        .notify(Uid::of("user", "bob"), Shipped { order: 9 })
        .await
        .expect("notify bob");
    let source = ctx
        .state::<Arc<dyn PanelNotificationSource>>()
        .expect("published notification source");

    let (alice, bob) = (viewer("alice"), viewer("bob"));
    assert_eq!(source.unread_count(&alice).await.unwrap(), 3);
    let first = source.page(&alice, None, 2).await.expect("first page");
    assert_eq!(first.notifications.len(), 2);
    let cursor = first.next.clone().expect("a second page");
    let second = source
        .page(&alice, Some(&cursor), 2)
        .await
        .expect("second page");
    assert_eq!((second.notifications.len(), &second.next), (1, &None));
    // 同一毫秒里连发的三条先后不作断言，只断言两页合起来恰好是 alice 的三条、没有重复，`url` 随正文带出。
    let plain = |title: &Text| match title {
        Text::Plain(text) => text.to_string(),
        Text::Message(key) => panic!("a literal title arrives as plain text, got key {key}"),
    };
    let mut titles: Vec<String> = first
        .notifications
        .iter()
        .chain(&second.notifications)
        .map(|item| plain(&item.title))
        .collect();
    titles.sort_unstable();
    assert_eq!(
        titles,
        ["Order 1 shipped", "Order 2 shipped", "Order 3 shipped"]
    );
    for item in first.notifications.iter().chain(&second.notifications) {
        let title = plain(&item.title);
        let order = title
            .trim_start_matches("Order ")
            .trim_end_matches(" shipped");
        assert_eq!(
            item.url.as_deref(),
            Some(format!("/orders/{order}").as_str())
        );
    }

    assert!(
        !source.mark_read(&alice, &foreign.id).await.unwrap(),
        "bob's notification is not alice's to mark"
    );
    assert_eq!(source.unread_count(&bob).await.unwrap(), 1);
    assert!(
        source
            .mark_read(&alice, &first.notifications[0].id)
            .await
            .unwrap()
    );
    assert_eq!(source.unread_count(&alice).await.unwrap(), 2);
    assert_eq!(source.mark_all_read(&alice).await.unwrap(), 2);
    assert_eq!(source.unread_count(&alice).await.unwrap(), 0);
    assert_eq!(source.unread_count(&bob).await.unwrap(), 1);

    assert_eq!(
        source.topic(&alice).as_deref(),
        Some("private:kxed.notifications.user:alice")
    );
    let bare = Viewer::authenticated("alice");
    assert_eq!(source.topic(&bare), None);
    let denied = source.unread_count(&bare).await.unwrap_err();
    assert_eq!(denied.kind(), ResourceErrorKind::Denied);
    let forged = source
        .page(&alice, Some("not a cursor"), 2)
        .await
        .unwrap_err();
    assert_eq!(forged.kind(), ResourceErrorKind::Invalid);

    app.shutdown().await.expect("shutdown");
}

//! 顶栏通知中心：未读数在首次进入与重挂时一致，全部已读后角标消失，只读得到自己的通知，订阅的 topic 到达即刷新。

use super::{Access, Counter};
use crate::fly::ResourceError;
use crate::fly::panel::{Panel, PanelNotification, PanelNotificationPage, PanelNotificationSource};
use crate::sdui::i18n::Builtin;
use crate::sdui::{ComponentFuture, LiveTest, LivecellRuntime, Locale, Text, Viewer};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

const DRAWER: &str = "field:$drawer.fly-notifications";

/// 按 subject 分开的站内信，每个操作只碰 viewer 自己的那一份。
#[derive(Default)]
struct Inboxes(Mutex<BTreeMap<String, Vec<PanelNotification>>>);

impl Inboxes {
    fn with(entries: &[(&str, &str, &str)]) -> Arc<Self> {
        let inboxes = Arc::new(Self::default());
        for (owner, id, title) in entries {
            inboxes.add(owner, id, title);
        }
        inboxes
    }

    fn add(&self, owner: &str, id: &str, title: &str) {
        self.push(owner, id, Text::plain(title.to_owned()), None);
    }

    fn push(&self, owner: &str, id: &str, title: Text, body: Option<Text>) {
        let item = PanelNotification {
            id: id.to_owned(),
            title,
            body,
            url: None,
            read_at: None,
            created_at: SystemTime::UNIX_EPOCH,
        };
        let mut all = self.0.lock().unwrap();
        all.entry(owner.to_owned()).or_default().insert(0, item);
    }

    fn unread(&self, owner: &str) -> usize {
        let all = self.0.lock().unwrap();
        let mine = all.get(owner).map(Vec::as_slice).unwrap_or_default();
        mine.iter().filter(|item| item.read_at.is_none()).count()
    }

    fn mark(&self, viewer: &Viewer, id: Option<&str>) -> u64 {
        let mut all = self.0.lock().unwrap();
        let mine = all.entry(owner(viewer)).or_default();
        let mut marked = 0;
        for item in mine.iter_mut() {
            if item.read_at.is_none() && id.is_none_or(|id| id == item.id) {
                item.read_at = Some(SystemTime::now());
                marked += 1;
            }
        }
        marked
    }
}

fn owner(viewer: &Viewer) -> String {
    viewer.subject().unwrap_or_default().to_owned()
}

impl PanelNotificationSource for Inboxes {
    fn unread_count<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        let count = self.unread(&owner(viewer)) as u64;
        Box::pin(async move { Ok(count) })
    }

    fn page<'a>(
        &'a self,
        viewer: &'a Viewer,
        after: Option<&'a str>,
        limit: usize,
    ) -> ComponentFuture<'a, Result<PanelNotificationPage, ResourceError>> {
        let all = self.0.lock().unwrap();
        let mine = all.get(&owner(viewer)).cloned().unwrap_or_default();
        let start = after
            .and_then(|cursor| mine.iter().position(|item| item.id == cursor))
            .map_or(0, |index| index + 1);
        let slice: Vec<_> = mine.iter().skip(start).take(limit).cloned().collect();
        let next = (start + slice.len() < mine.len())
            .then(|| slice.last().map(|item| item.id.clone()))
            .flatten();
        Box::pin(async move {
            Ok(PanelNotificationPage {
                notifications: slice,
                next,
            })
        })
    }

    fn mark_read<'a>(
        &'a self,
        viewer: &'a Viewer,
        id: &'a str,
    ) -> ComponentFuture<'a, Result<bool, ResourceError>> {
        let marked = self.mark(viewer, Some(id)) > 0;
        Box::pin(async move { Ok(marked) })
    }

    fn mark_all_read<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<u64, ResourceError>> {
        let marked = self.mark(viewer, None);
        Box::pin(async move { Ok(marked) })
    }

    fn topic(&self, viewer: &Viewer) -> Option<String> {
        Some(format!("private:inbox.{}", owner(viewer)))
    }
}

fn panel(inboxes: &Arc<Inboxes>) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .database_notifications(inboxes.clone())
        .page("work", "Workbench", || Counter {
            calls: Arc::default(),
            drops: Arc::default(),
        })
        .register(&runtime)
        .unwrap();
    runtime
}

fn alice() -> Viewer {
    Viewer::authenticated("alice")
}

async fn toggle_drawer(page: &mut LiveTest<'_>, open: bool) -> String {
    page.set(DRAWER, open).sync().await.unwrap();
    page.html().to_owned()
}

#[tokio::test]
async fn notifications_count_the_same_on_initial_mount_and_remount() {
    let inboxes = Inboxes::with(&[
        ("alice", "a1", "Invoice paid"),
        ("alice", "a2", "Order shipped"),
        ("bob", "b1", "Bob only"),
    ]);
    let runtime = panel(&inboxes);
    let mut page = runtime.test("/admin/work", alice()).await.unwrap();
    let initial = page.html();
    assert!(
        initial.contains("aria-label=\"Notifications, 2 unread\""),
        "{initial}"
    );
    assert!(initial.contains("kxed-action-badge"));

    // 浏览器带着还开着的 Drawer 重挂：列表随之取回，不停在加载态。
    let remounted = page
        .set(DRAWER, true)
        .remount_on(&runtime, "/admin/work")
        .await
        .unwrap();
    remounted
        .assert_see("aria-label=\"Notifications, 2 unread\"")
        .assert_see("Invoice paid")
        .assert_see("Order shipped")
        .assert_dont_see("Bob only");
}

#[tokio::test]
async fn notifications_mark_all_read_clears_the_badge_and_leaves_others_alone() {
    let inboxes = Inboxes::with(&[("alice", "a1", "Invoice paid"), ("bob", "b1", "Bob only")]);
    let runtime = panel(&inboxes);
    let mut page = runtime.test("/admin/work", alice()).await.unwrap();

    let opened = toggle_drawer(&mut page, true).await;
    assert!(
        opened.contains("Invoice paid") && opened.contains("Mark all as read"),
        "{opened}"
    );
    assert!(
        !opened.contains("Bob only"),
        "another viewer's notification leaked: {opened}"
    );

    // 别人的 id 标不了：浏览器回传的 id 只在 viewer 自己的站内信里查找。
    page.call("$fly-notifications.read", [json!("b1")])
        .await
        .unwrap();
    assert_eq!(inboxes.unread("bob"), 1);

    page.call("$fly-notifications.read-all", []).await.unwrap();
    let cleared = page.html();
    assert_eq!(inboxes.unread("alice"), 0);
    assert_eq!(inboxes.unread("bob"), 1);
    assert!(
        cleared.contains("aria-label=\"Notifications\""),
        "{cleared}"
    );
    assert!(!cleared.contains("kxed-action-badge"), "{cleared}");
    // 按钮留在原处不可用，拿着焦点的元素不消失；它不再带动作。
    assert!(cleared.contains("aria-disabled=\"true\""), "{cleared}");
    assert!(
        !cleared.contains("$fly-notifications.read-all"),
        "{cleared}"
    );
}

#[tokio::test]
async fn notifications_refresh_when_the_viewer_topic_is_published() {
    let inboxes = Inboxes::with(&[("alice", "a1", "Invoice paid")]);
    let runtime = panel(&inboxes);
    let mut page = runtime.test("/admin/work", alice()).await.unwrap();
    page.assert_see("Notifications, 1 unread");

    inboxes.add("alice", "a2", "Refund issued");
    assert_eq!(
        runtime
            .publish(
                "private:inbox.alice",
                "kxed.notification",
                json!({"id": "a2"})
            )
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        runtime
            .publish(
                "private:inbox.bob",
                "kxed.notification",
                json!({"id": "b9"})
            )
            .await
            .unwrap(),
        0
    );
    // 页锁按排队先后发放，publish 之后的命令一定排在 info 之后执行。
    let after = toggle_drawer(&mut page, false).await;
    assert!(after.contains("Notifications, 2 unread"), "{after}");
}

/// 目录 key 在打开 Drawer 时按页面语言取应用目录，同一条站内信在中文与英文页面各显示各的文案。
#[tokio::test]
async fn notification_message_keys_follow_the_page_locale() {
    let inboxes = Inboxes::with(&[]);
    let (title, body) = (Text::msg("welcome-title"), Some(Text::msg("welcome-body")));
    inboxes.push("alice", "a1", title, body);
    let runtime = panel(&inboxes);
    let messages = Builtin::new(&[
        (
            "en",
            "welcome-title = Welcome\nwelcome-body = Orders are under Orders",
        ),
        (
            "zh-CN",
            "welcome-title = 欢迎\nwelcome-body = 订单在「订单」下",
        ),
    ])
    .unwrap();
    let catalog = crate::fly::i18n::catalog_builder().unwrap();
    let catalog = catalog
        .override_sources(&messages.sources())
        .unwrap()
        .build();
    let supported = catalog.locales();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    for (locale, shown) in [
        ("zh-CN", ["欢迎", "订单在「订单」下"]),
        ("en", ["Welcome", "Orders are under Orders"]),
    ] {
        let locale = Locale::parse(locale).unwrap();
        let mut page = runtime
            .test_localized("/admin/work", alice(), locale)
            .await
            .unwrap();
        let opened = toggle_drawer(&mut page, true).await;
        assert!(shown.iter().all(|text| opened.contains(text)), "{opened}");
        assert!(!opened.contains("welcome-title"), "{opened}");
    }
}

#[tokio::test]
async fn notifications_stay_off_until_the_panel_turns_them_on() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .page("work", "Workbench", || Counter {
            calls: Arc::default(),
            drops: Arc::default(),
        })
        .register(&runtime)
        .unwrap();
    let page = runtime.mount("/admin/work", None, alice()).await.unwrap();
    assert!(!page.html.contains("fly-notifications"));
}

#[tokio::test]
async fn notification_pagination_caps_loaded_items_per_session() {
    let inboxes = Inboxes::with(&[]);
    for index in (1..=250).rev() {
        inboxes.add("alice", &format!("n{index}"), &format!("Notice #{index}#"));
    }
    let runtime = panel(&inboxes);
    let mut page = runtime.test("/admin/work", alice()).await.unwrap();
    let opened = toggle_drawer(&mut page, true).await;
    assert!(opened.contains("$fly-notifications.more"), "{opened}");

    for _ in 0..12 {
        page.call("$fly-notifications.more", []).await.unwrap();
    }
    let latest = page.html();
    assert!(latest.contains("Notice #200#"), "{latest}");
    assert!(!latest.contains("Notice #201#"), "{latest}");
    assert!(!latest.contains("$fly-notifications.more"), "{latest}");
}

#[tokio::test]
async fn remounted_open_drawer_refreshes_list_when_topic_arrives() {
    let inboxes = Inboxes::with(&[("alice", "a1", "Invoice paid")]);
    let runtime = panel(&inboxes);
    let mut page = runtime.test("/admin/work", alice()).await.unwrap();

    let mut remounted = page
        .set(DRAWER, true)
        .remount_on(&runtime, "/admin/work")
        .await
        .unwrap();
    remounted.assert_see("Invoice paid");

    // 重挂后抽屉保持打开，不重新点开抽屉时收到新通知 topic 必须同步刷新列表。
    inboxes.add("alice", "a2", "New alert after remount");
    assert_eq!(
        runtime
            .publish(
                "private:inbox.alice",
                "kxed.notification",
                json!({"id": "a2"})
            )
            .await
            .unwrap(),
        1
    );
    remounted.call("refresh", []).await.unwrap();
    remounted
        .assert_see("Notifications, 2 unread")
        .assert_see("New alert after remount");
}

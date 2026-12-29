//! 导航角标：首屏不等计数、按各自 viewer 取数、无权条目不取数、topic 只重取相关条目并在计数上升时提醒、内层组件的同名 topic 照常送达。

use super::{Counter, WORK_TOPIC};
use crate::fly::ResourceError;
use crate::fly::panel::{Panel, PanelAccess, PanelBadge};
use crate::sdui::{Color, ConnectOutcome, ConnectedPage, LiveTest, LivecellRuntime, Viewer};
use kxed_core::testing::EVENT_LIMIT;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const ORDERS: &str = "orders.changed";

struct Everyone;

impl PanelAccess for Everyone {
    async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, String> {
        Ok(viewer.is_authenticated())
    }
}

/// 按 subject 分开的待办数，每次取数记一笔，失败开关模拟存储故障。
#[derive(Default)]
struct Pending {
    counts: Mutex<BTreeMap<String, u64>>,
    calls: Mutex<Vec<String>>,
    failing: Mutex<bool>,
}

impl Pending {
    fn with(entries: &[(&str, u64)]) -> Arc<Self> {
        let pending = Arc::new(Self::default());
        for (owner, count) in entries {
            pending.set(owner, *count);
        }
        pending
    }

    fn set(&self, owner: &str, count: u64) {
        self.counts.lock().unwrap().insert(owner.to_string(), count);
    }

    fn calls(&self, owner: &str) -> usize {
        let calls = self.calls.lock().unwrap();
        calls.iter().filter(|call| call.as_str() == owner).count()
    }

    fn badge(self: &Arc<Self>) -> PanelBadge {
        let pending = self.clone();
        PanelBadge::count(move |viewer: Viewer| {
            let pending = pending.clone();
            async move {
                let owner = viewer.subject().unwrap_or_default().to_string();
                pending.calls.lock().unwrap().push(owner.clone());
                if *pending.failing.lock().unwrap() {
                    return Err(ResourceError::failed("orders store offline"));
                }
                Ok(pending
                    .counts
                    .lock()
                    .unwrap()
                    .get(&owner)
                    .copied()
                    .unwrap_or(0))
            }
        })
    }
}

fn counter() -> Counter {
    Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    }
}

fn panel(orders: PanelBadge, secret: PanelBadge) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    Panel::new("admin", "/admin", Arc::new(Everyone))
        .page("orders", "Orders", counter)
        .badge(orders)
        .authorized_page("secret", "Secret", counter, |viewer: Viewer| async move {
            Ok(viewer.subject() == Some("alice"))
        })
        .badge(secret)
        .register(&runtime)
        .unwrap();
    runtime
}

/// 导航角标里显示的文字，`None` 表示页面上没有角标。
fn badges(html: &str) -> Vec<String> {
    html.split("kxed-nav-badge")
        .skip(1)
        .filter_map(|rest| {
            let body = rest.split_once("</span>")?.0;
            let text = body.rsplit_once("<!--kx:t-->")?.1;
            Some(text.split_once("<!--")?.0.to_string())
        })
        .collect()
}

fn shows(html: &str, text: &str) -> bool {
    badges(html).iter().any(|badge| badge == text)
}

/// 页面内层事件：触发一次整页渲染，返回 info 之后的整页 HTML。
async fn refresh(page: &mut LiveTest<'_>) -> String {
    page.call("refresh", []).await.unwrap();
    page.html().to_owned()
}

/// 等过缺省的信号合并窗口，窗口结束时的那次取数在之后的页面命令之前完成。
async fn past_window() {
    tokio::time::sleep(Duration::from_secs(2)).await;
}

async fn attach(page: &mut LiveTest<'_>) -> ConnectedPage {
    match page.connect().await.unwrap() {
        ConnectOutcome::Attached(connected) => connected,
        other => panic!("expected an attached page, got {other:?}"),
    }
}

/// 连接上已经收到的推送，序列化后拼在一起；本页提醒以 `livecell-notifications` morph 送达。
fn pushed(connected: &mut ConnectedPage) -> String {
    let mut all = String::new();
    while let Ok(push) = connected.receiver.try_recv() {
        if push.applies_to(&connected.page)
            && let Some(effect) = push.effect()
        {
            all.push_str(
                &serde_json::to_string(&effect)
                    .unwrap()
                    .replace("\\\"", "\""),
            );
        }
    }
    all
}

async fn loaded<'a>(runtime: &'a LivecellRuntime, path: &str, who: &str) -> LiveTest<'a> {
    let mut page = runtime
        .test(path, Viewer::authenticated(who))
        .await
        .unwrap();
    page.wait_loaded(EVENT_LIMIT).await;
    page
}

#[tokio::test]
async fn badges_load_after_the_first_paint_and_count_for_each_viewer() {
    let orders = Pending::with(&[("alice", 3), ("bob", 0)]);
    let secret = Pending::with(&[("alice", 120), ("bob", 7)]);
    let runtime = panel(orders.badge(), secret.badge().max(99));

    let mut page = runtime
        .test("/admin/orders", Viewer::authenticated("alice"))
        .await
        .unwrap();
    assert!(badges(page.html()).is_empty(), "{}", page.html());
    page.wait_loaded(EVENT_LIMIT).await;
    assert!(shows(page.html(), "3"), "{}", page.html());
    assert!(shows(page.html(), "99+"), "{}", page.html());
    assert!(page.html().contains("kxed-color-danger"), "{}", page.html());

    // bob 看不到 Secret，它的计数一次也不取；Orders 是 0，不显示。
    let bob = loaded(&runtime, "/admin/orders", "bob").await;
    assert!(badges(bob.html()).is_empty(), "{}", bob.html());
    assert_eq!(secret.calls("bob"), 0);
    assert_eq!(orders.calls("bob"), 1);
}

#[tokio::test]
async fn remounted_pages_carry_their_badges_without_waiting() {
    let orders = Pending::with(&[("alice", 4)]);
    let runtime = panel(orders.badge(), Pending::with(&[]).badge());
    let mut page = loaded(&runtime, "/admin/orders", "alice").await;
    let remounted = page.remount_on(&runtime, "/admin/orders").await.unwrap();
    assert!(shows(remounted.html(), "4"), "{}", remounted.html());
}

#[tokio::test(start_paused = true)]
async fn a_published_topic_recounts_only_its_badges_and_alerts_on_increase() {
    let orders = Pending::with(&[("alice", 1)]);
    let secret = Pending::with(&[("alice", 5)]);
    let runtime = panel(
        orders.badge().topic(ORDERS).alert_on_increase(),
        secret.badge().topic("secret.changed"),
    );
    let mut page = loaded(&runtime, "/admin/orders", "alice").await;
    let mut connected = attach(&mut page).await;
    let secret_calls = secret.calls("alice");

    orders.set("alice", 3);
    assert_eq!(
        runtime.publish(ORDERS, "changed", json!({})).await.unwrap(),
        1
    );
    past_window().await;
    let raised = refresh(&mut page).await;
    assert!(shows(&raised, "3"), "{raised}");
    let alert = pushed(&mut connected);
    assert!(alert.contains("livecell-notifications"), "{alert}");
    assert!(alert.contains("Orders: 2 new, 3 in total"), "{alert}");
    assert!(alert.contains("data-level=\"warning\""), "{alert}");
    assert!(alert.contains("href=\"/admin/orders\""), "{alert}");
    assert_eq!(secret.calls("alice"), secret_calls);

    orders.set("alice", 2);
    runtime.publish(ORDERS, "changed", json!({})).await.unwrap();
    past_window().await;
    let lowered = refresh(&mut page).await;
    assert!(shows(&lowered, "2"), "{lowered}");
    let quiet = pushed(&mut connected);
    assert!(shows(&quiet, "2") && !quiet.contains("new,"), "{quiet}");
}

#[tokio::test(start_paused = true)]
async fn failed_counts_hide_the_badge_and_never_alert() {
    let orders = Pending::with(&[("alice", 2)]);
    let runtime = panel(
        orders.badge().topic(ORDERS).alert_on_increase(),
        Pending::with(&[]).badge(),
    );
    let mut page = loaded(&runtime, "/admin/orders", "alice").await;
    let mut connected = attach(&mut page).await;
    assert!(shows(page.html(), "2"));

    *orders.failing.lock().unwrap() = true;
    runtime.publish(ORDERS, "changed", json!({})).await.unwrap();
    past_window().await;
    let failed = refresh(&mut page).await;
    assert!(badges(&failed).is_empty(), "{failed}");

    // 恢复后的第一次计数没有可比的上一个值，不弹提醒。
    *orders.failing.lock().unwrap() = false;
    orders.set("alice", 9);
    runtime.publish(ORDERS, "changed", json!({})).await.unwrap();
    past_window().await;
    let recovered = refresh(&mut page).await;
    assert!(shows(&recovered, "9"), "{recovered}");
    let quiet = pushed(&mut connected);
    assert!(shows(&quiet, "9") && !quiet.contains("new,"), "{quiet}");
}

/// 同一 topic 的一串信号在窗口内只取数一次，最终计数是最后一次写入的值，提醒按合并后的差值只弹一次；窗口结束后的信号开下一个窗口。
#[tokio::test(start_paused = true)]
async fn a_burst_of_signals_is_counted_once_per_window() {
    let orders = Pending::with(&[("alice", 1)]);
    let runtime = panel(
        orders.badge().topic(ORDERS).alert_on_increase(),
        Pending::with(&[]).badge(),
    );
    let mut page = loaded(&runtime, "/admin/orders", "alice").await;
    let mut connected = attach(&mut page).await;
    let counted = orders.calls("alice");

    for count in 2..=6 {
        orders.set("alice", count);
        runtime.publish(ORDERS, "changed", json!({})).await.unwrap();
    }
    let within = refresh(&mut page).await;
    assert!(shows(&within, "1"), "{within}");
    assert_eq!(orders.calls("alice"), counted);

    past_window().await;
    let merged = refresh(&mut page).await;
    assert!(shows(&merged, "6"), "{merged}");
    assert_eq!(orders.calls("alice"), counted + 1);
    let alerts = pushed(&mut connected);
    assert_eq!(
        alerts.matches("data-notification-id=").count(),
        1,
        "{alerts}"
    );
    assert!(alerts.contains("Orders: 5 new, 6 in total"), "{alerts}");

    orders.set("alice", 7);
    runtime.publish(ORDERS, "changed", json!({})).await.unwrap();
    past_window().await;
    let next = refresh(&mut page).await;
    assert!(shows(&next, "7"), "{next}");
    assert_eq!(orders.calls("alice"), counted + 2);
    assert!(pushed(&mut connected).contains("Orders: 1 new, 7 in total"));
}

/// `coalesce_within` 改窗口长度：缺省窗口已过但自定窗口未到时不取数。
#[tokio::test(start_paused = true)]
async fn the_coalescing_window_follows_the_badge_setting() {
    let orders = Pending::with(&[("alice", 1)]);
    let runtime = panel(
        orders
            .badge()
            .topic(ORDERS)
            .coalesce_within(Duration::from_secs(5)),
        Pending::with(&[]).badge(),
    );
    let mut page = loaded(&runtime, "/admin/orders", "alice").await;
    let counted = orders.calls("alice");
    orders.set("alice", 3);
    runtime.publish(ORDERS, "changed", json!({})).await.unwrap();
    past_window().await;
    assert!(shows(&refresh(&mut page).await, "1"));
    assert_eq!(orders.calls("alice"), counted);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(shows(&refresh(&mut page).await, "3"));
    assert_eq!(orders.calls("alice"), counted + 1);
}

/// 没有 topic 时按间隔重取：间隔到期后计数更新，上升同样提醒。
#[tokio::test(start_paused = true)]
async fn badges_refresh_on_their_interval_without_a_topic() {
    let orders = Pending::with(&[("alice", 1)]);
    let runtime = panel(
        orders
            .badge()
            .refresh_every(Duration::from_secs(60))
            .alert_on_increase(),
        Pending::with(&[]).badge(),
    );
    let mut page = loaded(&runtime, "/admin/orders", "alice").await;
    let mut connected = attach(&mut page).await;
    orders.set("alice", 4);
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert!(shows(&refresh(&mut page).await, "1"));

    tokio::time::sleep(Duration::from_secs(31)).await;
    let ticked = refresh(&mut page).await;
    assert!(shows(&ticked, "4"), "{ticked}");
    let alert = pushed(&mut connected);
    assert!(alert.contains("Orders: 3 new, 4 in total"), "{alert}");
}

#[tokio::test(start_paused = true)]
async fn inner_components_still_receive_a_topic_shared_with_a_badge() {
    let orders = Pending::with(&[("alice", 1)]);
    let calls = Arc::new(AtomicUsize::new(0));
    let runtime = LivecellRuntime::default();
    let inner = calls.clone();
    Panel::new("admin", "/admin", Arc::new(Everyone))
        .page("work", "Work", move || Counter {
            calls: inner.clone(),
            drops: Arc::default(),
        })
        .badge(orders.badge().topic(WORK_TOPIC))
        .register(&runtime)
        .unwrap();
    let mut page = loaded(&runtime, "/admin/work", "alice").await;
    let mounted = calls.load(Ordering::SeqCst);

    orders.set("alice", 6);
    runtime
        .publish(WORK_TOPIC, "changed", json!({}))
        .await
        .unwrap();
    past_window().await;
    let after = refresh(&mut page).await;
    assert!(shows(&after, "6"), "{after}");
    // 内层组件收到 info 一次，加上 refresh 事件一次。
    assert_eq!(calls.load(Ordering::SeqCst), mounted + 2);
}

#[tokio::test]
async fn dot_badges_keep_the_count_for_screen_readers_only() {
    let orders = Pending::with(&[("alice", 12)]);
    let runtime = panel(
        orders.badge().dot().color(Color::Warning),
        Pending::with(&[]).badge(),
    );
    let page = loaded(&runtime, "/admin/orders", "alice").await;
    let html = page.html();
    assert!(html.contains("kxed-nav-badge-dot"), "{html}");
    assert!(html.contains("kxed-color-warning"), "{html}");
    assert!(shows(html, "12"), "{html}");
}

#[tokio::test]
async fn a_badge_before_any_navigable_page_is_ignored() {
    let runtime = LivecellRuntime::default();
    let orders = Pending::with(&[("alice", 5)]);
    Panel::new("admin", "/admin", Arc::new(Everyone))
        .hidden_page("detail", counter)
        .badge(orders.badge())
        .page("work", "Work", counter)
        .register(&runtime)
        .unwrap();
    let page = loaded(&runtime, "/admin/work", "alice").await;
    assert!(badges(page.html()).is_empty(), "{}", page.html());
    assert_eq!(orders.calls("alice"), 0);
}

/// 角标藏在顶栏下拉、别的业务域或收起的分组里时，一级入口留一个状态点；计数为 0 时不留。
#[tokio::test]
async fn group_entries_carry_a_pending_dot_while_a_member_has_a_badge() {
    let cases = [
        (crate::fly::Layout::top(), 2, true),
        (crate::fly::Layout::top(), 0, false),
        (crate::fly::Layout::mix(), 2, true),
        (crate::fly::Layout::mix(), 0, false),
    ];
    for (layout, count, expected) in cases {
        let orders = Pending::with(&[("alice", count)]);
        let runtime = LivecellRuntime::default();
        Panel::new("admin", "/admin", Arc::new(Everyone))
            .layout(layout)
            .page("work", "Work", counter)
            .group("Sales", |panel| {
                panel
                    .page("orders", "Orders", counter)
                    .badge(orders.badge())
            })
            .register(&runtime)
            .unwrap();
        let page = loaded(&runtime, "/admin/work", "alice").await;
        let topbar = page
            .html()
            .split("data-kxed-topnav=")
            .nth(1)
            .and_then(|rest| rest.split("</nav>").next())
            .unwrap_or_default()
            .to_string();
        let trigger = topbar
            .split("Sales")
            .nth(1)
            .and_then(|rest| rest.split("</li>").next())
            .and_then(|rest| rest.split("kxed-nav-badge").next())
            .unwrap_or_default();
        assert_eq!(trigger.contains("kxed-nav-pending"), expected, "{topbar}");
    }
}

/// 合并窗口结束时若权限校验临时失败，窗口占位仍必须释放，恢复后下一次信号能重新开窗并更新角标。
#[tokio::test(start_paused = true)]
async fn badge_coalesce_window_recovers_after_transient_access_error() {
    struct ToggleFailure(std::sync::atomic::AtomicBool);

    impl PanelAccess for ToggleFailure {
        async fn allows(&self, _: &str, viewer: &Viewer, _: &str) -> Result<bool, String> {
            if self.0.load(Ordering::SeqCst) {
                return Err("temporary auth outage".to_owned());
            }
            Ok(viewer.is_authenticated())
        }
    }

    let auth = Arc::new(ToggleFailure(std::sync::atomic::AtomicBool::new(false)));
    let orders = Pending::with(&[("alice", 1)]);
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", auth.clone())
        .page("orders", "Orders", counter)
        .badge(orders.badge().topic(ORDERS))
        .register(&runtime)
        .unwrap();

    let mut page = loaded(&runtime, "/admin/orders", "alice").await;
    assert!(shows(page.html(), "1"));

    // 发信号开合并窗口，在窗口结束前注入权限服务瞬态故障。
    orders.set("alice", 4);
    runtime.publish(ORDERS, "changed", json!({})).await.unwrap();
    auth.0.store(true, Ordering::SeqCst);
    past_window().await;
    tokio::task::yield_now().await;

    // 故障恢复后再次发布信号：窗口未被锁死，能够重新开窗并刷新为最新值。
    auth.0.store(false, Ordering::SeqCst);
    orders.set("alice", 7);
    runtime.publish(ORDERS, "changed", json!({})).await.unwrap();
    past_window().await;
    let recovered = refresh(&mut page).await;
    assert!(shows(&recovered, "7"), "{recovered}");
}

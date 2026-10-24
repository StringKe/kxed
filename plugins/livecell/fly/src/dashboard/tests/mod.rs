//! 仪表盘页经真实 runtime 走 mount、刷新与重试事件：每块卡片各自落下取数结论，相邻卡片不受影响，
//! 刷新遇到暂时故障保留上一次读数并标过期，撤权后读数撤下，超时与失败的卡片可以单独重取。

mod first_screen;
mod loading;
mod outcomes;

use super::{DashboardContract, DashboardWidget, DashboardWidgets, WidgetData};
use crate::panel::{Panel, PanelAccess};
use crate::ResourceError;
use kxed_core::testing::EVENT_LIMIT;
use kxed_livecell_sdui::{
    ClientKind, ConnectOutcome, ConnectedPage, Effect, Html, LiveComponent, LivecellRuntime,
    MountedPage, PageLanguage, RenderCtx, ServerMessage, Stat, StatWidget, Viewer,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Outcome = Arc<Mutex<Result<WidgetData<f64>, ResourceError>>>;

/// 2026-10-19 当天 UTC 的某个时刻。
fn at(hour: u64, minute: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_792_368_000 + hour * 3600 + minute * 60)
}

/// 一块读数卡片：取数结果由用例随时改写，`loads` 记下被取了几次。
#[derive(Clone)]
struct Reading {
    heading: &'static str,
    outcome: Outcome,
    loads: Arc<AtomicUsize>,
}

impl Reading {
    fn loads(&self) -> usize {
        self.loads.load(Ordering::SeqCst)
    }

    fn answer(&self, result: Result<WidgetData<f64>, ResourceError>) {
        *self.outcome.lock().unwrap() = result;
    }
}

impl DashboardWidget for Reading {
    type Data = f64;
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<f64>, ResourceError> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        self.outcome.lock().unwrap().clone()
    }

    fn build(&self, total: Option<&f64>) -> StatWidget {
        let card = StatWidget::make().heading(self.heading);
        match total {
            Some(total) => card.stat(Stat::number("Total", *total).currency("¥")),
            None => card,
        }
    }
}

fn reading(heading: &'static str, result: Result<WidgetData<f64>, ResourceError>) -> Reading {
    Reading {
        heading,
        outcome: Arc::new(Mutex::new(result)),
        loads: Arc::default(),
    }
}

struct Board(Vec<Reading>);

impl DashboardContract for Board {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn icon() -> Option<Html> {
        Some(Html::text("overview-icon"))
    }

    fn refresh_label(_page: &impl PageLanguage) -> Option<String> {
        Some("Refresh".to_string())
    }

    fn widgets(&self) -> DashboardWidgets {
        self.0
            .iter()
            .cloned()
            .fold(DashboardWidgets::new(), DashboardWidgets::widget)
    }
}

struct Open(AtomicBool);

impl PanelAccess for Open {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(self.0.load(Ordering::SeqCst))
    }
}

struct Work;

impl LiveComponent for Work {
    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        Html::text("Work queue")
    }
}

fn runtime_with<D: DashboardContract>(
    factory: impl Fn() -> D + Send + Sync + 'static,
    access: Arc<Open>,
) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", access)
        .dashboard("/", factory)
        .page("work", "Work", || Work)
        .register(&runtime)
        .unwrap();
    runtime
}

fn runtime(cards: Vec<Reading>, access: Arc<Open>) -> LivecellRuntime {
    runtime_with(move || Board(cards.clone()), access)
}

fn open() -> Arc<Open> {
    Arc::new(Open(AtomicBool::new(true)))
}

fn card<'a>(markup: &'a str, heading: &str) -> &'a str {
    let at = markup
        .find(&format!(">{heading}</h3>"))
        .expect("card heading");
    let start = markup[..at].rfind("<section").expect("card start");
    let end = at + markup[at..].find("</section>").expect("card end");
    &markup[start..end]
}

fn morphed(reply: &ServerMessage) -> String {
    reply
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .collect()
}

/// 像浏览器那样连上刚进入的页面：握手前取完的卡片随回执的 morph 到达，之后取完的经推送到达。
async fn connected(
    runtime: &LivecellRuntime,
    page: &MountedPage,
    viewer: &Viewer,
) -> (String, ConnectedPage) {
    let mut handshake =
        crate::resource::tests::message(page, "connect", page.revision, vec![], vec![]);
    handshake.kind = ClientKind::Connect;
    handshake.target = "connect".to_string();
    let ConnectOutcome::Attached(connected) = runtime.connect(handshake, viewer).await.unwrap()
    else {
        panic!("expected an attached page");
    };
    let html = match morphed(&connected.response) {
        html if html.is_empty() => page.html.__rendered().to_string(),
        html => html,
    };
    (html, connected)
}

/// 下一次整页推送的 HTML。
async fn pushed(connected: &mut ConnectedPage) -> String {
    let next = async {
        loop {
            let push = connected.receiver.recv().await.unwrap();
            if let (true, Some(Effect::Morph { html, .. })) =
                (push.applies_to(&connected.page), push.effect())
            {
                return html;
            }
        }
    };
    tokio::time::timeout(EVENT_LIMIT, next)
        .await
        .unwrap_or_else(|_| panic!("no page morph was pushed within {EVENT_LIMIT:?}"))
}

/// 进入页面后各卡片在后台取数：连上页面，等到没有加载中的卡片，返回那一刻的整页 HTML。
pub(crate) async fn settled(
    runtime: &LivecellRuntime,
    page: &MountedPage,
    viewer: &Viewer,
) -> String {
    let (mut html, mut connected) = connected(runtime, page, viewer).await;
    let rounds = async {
        while html.contains("data-state=\"loading\"") {
            html = pushed(&mut connected).await;
        }
    };
    if tokio::time::timeout(EVENT_LIMIT, rounds).await.is_err() {
        panic!("dashboard cards were still loading after {EVENT_LIMIT:?}");
    }
    html
}

/// alice 进入 `/admin`，全部卡片取完后的整页 HTML。
async fn opened(runtime: &LivecellRuntime) -> String {
    let viewer = Viewer::authenticated("alice");
    let page = runtime.mount("/admin", None, viewer.clone()).await.unwrap();
    settled(runtime, &page, &viewer).await
}

#[tokio::test]
async fn the_panel_still_guards_the_dashboard_entry() {
    let cards = vec![reading("Revenue", Ok(WidgetData::empty()))];
    let runtime = runtime(cards, Arc::new(Open(AtomicBool::new(false))));
    let denied = runtime
        .mount("/admin", None, Viewer::authenticated("alice"))
        .await;
    assert!(denied.is_err());
}

/// 当前页的导航链接：带 `aria-current` 的那一个 `<a>` 的开标签。
fn current_link(html: &str) -> &str {
    let at = html.find("aria-current=\"page\"").expect("current link");
    let start = html[..at].rfind("<a").expect("link start");
    let end = at + html[at..].find('>').expect("link tag end");
    &html[start..end]
}

#[tokio::test]
async fn the_panel_home_dashboard_is_current_only_on_its_own_address() {
    let cards = vec![reading("Revenue", Ok(WidgetData::empty()))];
    let runtime = runtime(cards, open());
    let viewer = Viewer::authenticated("alice");

    let home = runtime.mount("/admin", None, viewer.clone()).await.unwrap();
    let html = home.html.__rendered();
    assert_eq!(html.matches("aria-current=\"page\"").count(), 1, "{html}");
    assert!(current_link(html).contains("href=\"/admin\""), "{html}");

    let work = runtime.mount("/admin/work", None, viewer).await.unwrap();
    let html = work.html.__rendered();
    assert_eq!(html.matches("aria-current=\"page\"").count(), 1, "{html}");
    assert!(
        current_link(html).contains("href=\"/admin/work\""),
        "{html}"
    );
}

/// 仪表盘的导航条目带 `DashboardContract::icon`，与 Resource 条目同一种写法。
#[tokio::test]
async fn the_dashboard_entry_carries_its_icon() {
    let cards = vec![reading("Revenue", Ok(WidgetData::empty()))];
    let runtime = runtime(cards, open());
    let work = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = work.html.__rendered();
    assert!(html.contains(">overview-icon<"), "{html}");
}

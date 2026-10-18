//! 仪表盘页经真实 runtime 走 mount 与刷新事件：每块卡片各自落下取数结论，相邻卡片不受影响，
//! 刷新遇到暂时故障保留上一次读数并标过期，撤权后读数撤下。

use super::{DashboardContract, DashboardWidget, DashboardWidgets, WidgetData, ACTION_REFRESH};
use crate::panel::{Panel, PanelAccess};
use crate::resource::tests::{call, message};
use crate::ResourceError;
use kxed_livecell_sdui::{
    Effect, Html, LiveComponent, LivecellRuntime, PageLanguage, RenderCtx, ServerMessage, Stat,
    StatWidget, Viewer,
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type Outcome = Arc<Mutex<Result<WidgetData, ResourceError>>>;

struct Reading {
    heading: &'static str,
    outcome: Outcome,
}

impl DashboardWidget for Reading {
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData, ResourceError> {
        self.outcome.lock().unwrap().clone()
    }

    fn widget(&self, data: &Value) -> StatWidget {
        let total = data["total"].as_f64().unwrap_or_default();
        StatWidget::make()
            .heading(self.heading)
            .stat(Stat::number("Total", total).currency("¥"))
    }
}

struct Board(Vec<(&'static str, Outcome)>);

impl DashboardContract for Board {
    fn label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn refresh_label(_page: &impl PageLanguage) -> Option<String> {
        Some("Refresh".to_string())
    }

    fn widgets(&self) -> DashboardWidgets {
        self.0
            .iter()
            .fold(DashboardWidgets::new(), |widgets, (heading, outcome)| {
                widgets.widget(Reading {
                    heading,
                    outcome: outcome.clone(),
                })
            })
    }
}

struct Open(AtomicBool);

impl PanelAccess for Open {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(self.0.load(Ordering::SeqCst))
    }
}

fn outcome(result: Result<WidgetData, ResourceError>) -> Outcome {
    Arc::new(Mutex::new(result))
}

struct Work;

impl LiveComponent for Work {
    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        Html::text("Work queue")
    }
}

fn runtime(cards: Vec<(&'static str, Outcome)>, access: Arc<Open>) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", access)
        .dashboard("/", move || Board(cards.clone()))
        .page("work", "Work", || Work)
        .register(&runtime)
        .unwrap();
    runtime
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

#[tokio::test]
async fn each_card_states_its_own_outcome_without_affecting_its_neighbours() {
    let cards = vec![
        (
            "Revenue",
            outcome(Ok(
                WidgetData::new(json!({"total": 1234.5})).with_updated_at("10:42")
            )),
        ),
        ("Refunds", outcome(Ok(WidgetData::empty()))),
        (
            "Payouts",
            outcome(Err(ResourceError::failed("connection refused at 10.0.0.7"))),
        ),
        (
            "Ledger",
            outcome(Err(ResourceError::unconfirmed("May have taken effect"))),
        ),
        (
            "Payroll",
            outcome(Err(ResourceError::denied("Finance only"))),
        ),
        (
            "Archive",
            outcome(Err(ResourceError::not_found("No archive"))),
        ),
        (
            "Backlog",
            outcome(Err(ResourceError::conflict("Rebuild the summary first"))),
        ),
        (
            "Forecast",
            outcome(Ok(WidgetData::new(json!({"total": 7}))
                .with_updated_at("09:00")
                .with_stale(true))),
        ),
    ];
    let runtime = runtime(cards, Arc::new(Open(AtomicBool::new(true))));
    let mounted = runtime
        .mount("/admin", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = mounted.html.__rendered();

    assert!(html.contains(">Overview<"), "{html}");
    assert!(html.contains(ACTION_REFRESH), "{html}");
    assert!(!html.contains("10.0.0.7"), "{html}");

    let ready = card(html, "Revenue");
    assert!(ready.contains(">¥1,234.50<"), "{ready}");
    assert!(ready.contains("Updated 10:42"), "{ready}");
    assert!(!ready.contains("data-state="), "{ready}");

    let empty = card(html, "Refunds");
    assert!(empty.contains("data-state=\"empty\""), "{empty}");
    assert!(empty.contains("No data"), "{empty}");
    assert!(!empty.contains("¥0.00"), "{empty}");

    let failed = card(html, "Payouts");
    assert!(failed.contains("data-state=\"error\""), "{failed}");
    assert!(failed.contains("role=\"alert\""), "{failed}");
    assert!(failed.contains("Unable to load"), "{failed}");

    let unconfirmed = card(html, "Ledger");
    assert!(unconfirmed.contains("Unable to load"), "{unconfirmed}");
    assert!(
        !unconfirmed.contains("May have taken effect"),
        "{unconfirmed}"
    );

    let denied = card(html, "Payroll");
    assert!(denied.contains("data-state=\"forbidden\""), "{denied}");
    assert!(!denied.contains('¥'), "{denied}");

    let missing = card(html, "Archive");
    assert!(missing.contains("data-state=\"not-found\""), "{missing}");

    let conflict = card(html, "Backlog");
    assert!(conflict.contains("Rebuild the summary first"), "{conflict}");

    let stale = card(html, "Forecast");
    assert!(stale.contains(">¥7.00<"), "{stale}");
    assert!(stale.contains("data-kxed-stale=\"true\""), "{stale}");
    assert!(
        stale.contains("May be out of date; updated 09:00"),
        "{stale}"
    );
}

#[tokio::test]
async fn refresh_keeps_the_last_reading_on_a_transient_failure_and_drops_it_when_denied() {
    let revenue = outcome(Ok(
        WidgetData::new(json!({"total": 10})).with_updated_at("10:00")
    ));
    let runtime = runtime(
        vec![("Revenue", revenue.clone())],
        Arc::new(Open(AtomicBool::new(true))),
    );
    let viewer = Viewer::authenticated("alice");
    let page = runtime.mount("/admin", None, viewer.clone()).await.unwrap();
    let refresh = |id: &str, revision: u64| {
        message(
            &page,
            id,
            revision,
            vec![],
            vec![call(ACTION_REFRESH, vec![])],
        )
    };

    *revenue.lock().unwrap() = Err(ResourceError::failed("timeout"));
    let timed_out = runtime
        .handle(refresh("timeout", 0), &viewer)
        .await
        .unwrap();
    assert_eq!(timed_out.error, None);
    let html = morphed(&timed_out);
    let kept = card(&html, "Revenue");
    assert!(kept.contains(">¥10.00<"), "{kept}");
    assert!(kept.contains("data-kxed-stale=\"true\""), "{kept}");
    assert!(kept.contains("May be out of date; updated 10:00"), "{kept}");

    *revenue.lock().unwrap() = Err(ResourceError::unconfirmed("lost reply"));
    let unconfirmed = runtime
        .handle(refresh("unconfirmed", timed_out.revision), &viewer)
        .await
        .unwrap();
    let html = morphed(&unconfirmed);
    let kept = card(&html, "Revenue");
    assert!(kept.contains(">¥10.00<"), "{kept}");
    assert!(kept.contains("data-kxed-stale=\"true\""), "{kept}");

    *revenue.lock().unwrap() = Err(ResourceError::denied("revoked"));
    let revoked = runtime
        .handle(refresh("revoked", unconfirmed.revision), &viewer)
        .await
        .unwrap();
    let html = morphed(&revoked);
    let denied = card(&html, "Revenue");
    assert!(denied.contains("data-state=\"forbidden\""), "{denied}");
    assert!(!denied.contains("¥10.00"), "{denied}");

    *revenue.lock().unwrap() = Ok(WidgetData::new(json!({"total": 20})));
    let restored = runtime
        .handle(refresh("restored", revoked.revision), &viewer)
        .await
        .unwrap();
    let html = morphed(&restored);
    let fresh = card(&html, "Revenue");
    assert!(fresh.contains(">¥20.00<"), "{fresh}");
    assert!(!fresh.contains("data-kxed-stale"), "{fresh}");
}

#[tokio::test]
async fn the_panel_still_guards_the_dashboard_entry() {
    let cards = vec![("Revenue", outcome(Ok(WidgetData::empty())))];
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
    let cards = vec![("Revenue", outcome(Ok(WidgetData::empty())))];
    let runtime = runtime(cards, Arc::new(Open(AtomicBool::new(true))));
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

use super::{card, morphed, open, reading, runtime, runtime_with, Reading};
use crate::dashboard::{
    DashboardContract, DashboardWidget, DashboardWidgets, WidgetData, ACTION_RETRY,
    WIDGET_LOAD_CONCURRENCY,
};
use crate::resource::tests::{call, message};
use crate::ResourceError;
use kxed_livecell_sdui::{PageLanguage, StatWidget, Viewer};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[tokio::test]
async fn a_failed_card_retries_on_its_own_without_reloading_its_neighbours() {
    let revenue = reading("Revenue", Ok(WidgetData::new(10.0)));
    let payouts = reading("Payouts", Err(ResourceError::failed("connection reset")));
    let runtime = runtime(vec![revenue.clone(), payouts.clone()], open());
    let viewer = Viewer::authenticated("alice");
    let page = runtime.mount("/admin", None, viewer.clone()).await.unwrap();
    let html = page.html.__rendered();
    let failed = card(html, "Payouts");
    assert!(failed.contains("Unable to load"), "{failed}");
    assert!(
        failed.contains(&format!("data-livecell-click=\"{ACTION_RETRY}\"")),
        "{failed}"
    );
    assert!(failed.contains("data-livecell-params=\"[1]\""), "{failed}");
    assert!(!card(html, "Revenue").contains(ACTION_RETRY), "{html}");

    payouts.answer(Ok(WidgetData::new(30.0)));
    let retry = |id: &str, revision: u64, index| {
        message(
            &page,
            id,
            revision,
            vec![],
            vec![call(ACTION_RETRY, vec![json!(index)])],
        )
    };
    let retried = runtime.handle(retry("retry", 0, 1), &viewer).await.unwrap();
    assert_eq!(retried.error, None);
    let html = morphed(&retried);
    assert!(card(&html, "Payouts").contains(">¥30.00<"), "{html}");
    assert!(card(&html, "Revenue").contains(">¥10.00<"), "{html}");
    assert_eq!((revenue.loads(), payouts.loads()), (1, 2));

    let unknown = runtime
        .handle(retry("unknown", retried.revision, 9), &viewer)
        .await
        .unwrap();
    assert!(unknown.error.is_some());
    assert_eq!((revenue.loads(), payouts.loads()), (1, 2));
}

/// 取数一直不返回的卡片。
struct Stuck;

impl DashboardWidget for Stuck {
    type Data = ();
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<()>, ResourceError> {
        std::future::pending().await
    }

    fn build(&self, _data: Option<&()>) -> StatWidget {
        StatWidget::make().heading("Slow")
    }
}

struct SlowBoard(Reading);

impl DashboardContract for SlowBoard {
    fn label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new().widget(Stuck).widget(self.0.clone())
    }
}

/// 暂停的时钟在运行时空闲时直接拨到期限，一张卡片永不返回也只拖到 `WIDGET_LOAD_TIMEOUT`。
#[tokio::test(start_paused = true)]
async fn a_card_past_the_load_deadline_shows_a_read_failure_and_the_page_still_opens() {
    let revenue = reading("Revenue", Ok(WidgetData::new(10.0)));
    let card_source = revenue.clone();
    let runtime = runtime_with(move || SlowBoard(card_source.clone()), open());
    let page = runtime
        .mount("/admin", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = page.html.__rendered();
    let slow = card(html, "Slow");
    assert!(slow.contains("data-state=\"error\""), "{slow}");
    assert!(slow.contains("Unable to load"), "{slow}");
    assert!(slow.contains("data-livecell-params=\"[0]\""), "{slow}");
    assert!(card(html, "Revenue").contains(">¥10.00<"), "{html}");
}

/// 记录同时在途的取数数目；每次取数让出几次执行权，限流不生效时全部卡片会同时在途。
#[derive(Clone, Default)]
struct Gauge {
    in_flight: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
    done: Arc<AtomicUsize>,
}

struct Counted(Gauge);

impl DashboardWidget for Counted {
    type Data = ();
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<()>, ResourceError> {
        let now = self.0.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.0.peak.fetch_max(now, Ordering::SeqCst);
        for _ in 0..3 {
            tokio::task::yield_now().await;
        }
        self.0.in_flight.fetch_sub(1, Ordering::SeqCst);
        self.0.done.fetch_add(1, Ordering::SeqCst);
        Ok(WidgetData::empty())
    }

    fn build(&self, _data: Option<&()>) -> StatWidget {
        StatWidget::make().heading("Counted")
    }
}

struct Crowd(Gauge);

impl DashboardContract for Crowd {
    fn label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn widgets(&self) -> DashboardWidgets {
        (0..WIDGET_LOAD_CONCURRENCY * 3).fold(DashboardWidgets::new(), |widgets, _| {
            widgets.widget(Counted(self.0.clone()))
        })
    }
}

#[tokio::test]
async fn card_loads_stay_within_the_concurrency_limit() {
    let gauge = Gauge::default();
    let source = gauge.clone();
    let runtime = runtime_with(move || Crowd(source.clone()), open());
    runtime
        .mount("/admin", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    assert_eq!(
        gauge.done.load(Ordering::SeqCst),
        WIDGET_LOAD_CONCURRENCY * 3
    );
    assert_eq!(gauge.peak.load(Ordering::SeqCst), WIDGET_LOAD_CONCURRENCY);
}

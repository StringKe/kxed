use super::{card, morphed, open, reading, runtime, runtime_with, Reading};
use crate::dashboard::{
    DashboardContract, DashboardWidget, DashboardWidgets, WidgetData, ACTION_RETRY,
    WIDGET_LOAD_CONCURRENCY, WIDGET_LOAD_TIMEOUT, WIDGET_ROUND_TIMEOUT,
};
use crate::resource::tests::{call, message};
use crate::ResourceError;
use kxed_livecell_sdui::{PageLanguage, Stat, StatWidget, Viewer};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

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

/// 像一次真实查询那样第一次 poll 取不完的卡片，`delay` 之后才返回读数。
struct Paced {
    heading: String,
    delay: Duration,
}

impl DashboardWidget for Paced {
    type Data = u64;
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<u64>, ResourceError> {
        tokio::task::yield_now().await;
        tokio::time::sleep(self.delay).await;
        Ok(WidgetData::new(7))
    }

    fn build(&self, total: Option<&u64>) -> StatWidget {
        let card = StatWidget::make().heading(self.heading.clone());
        match total {
            Some(total) => card.stat(Stat::number("Total", *total)),
            None => card,
        }
    }
}

fn paced(heading: impl Into<String>, delay: Duration) -> Paced {
    Paced {
        heading: heading.into(),
        delay,
    }
}

struct SlowBoard(Reading);

impl DashboardContract for SlowBoard {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new().widget(Stuck).widget(self.0.clone())
    }
}

/// 暂停的时钟在运行时空闲时直接拨到期限，一张卡片永不返回也只拖到 `WIDGET_LOAD_TIMEOUT`。
#[tokio::test(start_paused = true)]
async fn a_card_past_the_load_deadline_shows_a_timeout_and_the_page_still_opens() {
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
    assert!(slow.contains("Loading timed out"), "{slow}");
    assert!(!slow.contains("Unable to load"), "{slow}");
    assert!(slow.contains("data-livecell-params=\"[0]\""), "{slow}");
    assert!(card(html, "Revenue").contains(">¥10.00<"), "{html}");
}

/// 第 1 块卡住，其后排着比并发上限多一块的卡片。
struct Queue;

impl DashboardContract for Queue {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn widgets(&self) -> DashboardWidgets {
        (1..=WIDGET_LOAD_CONCURRENCY + 1)
            .fold(DashboardWidgets::new().widget(Stuck), |widgets, n| {
                widgets.widget(paced(format!("Card {n}"), Duration::ZERO))
            })
    }
}

/// 已取完的卡片立即让出名额：排在并发上限之后的卡片照常开始取数并显示读数，只有卡住的那块超时。
#[tokio::test(start_paused = true)]
async fn a_stuck_card_does_not_hold_back_the_cards_queued_behind_it() {
    let runtime = runtime_with(|| Queue, open());
    let page = runtime
        .mount("/admin", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = page.html.__rendered();
    assert!(card(html, "Slow").contains("Loading timed out"), "{html}");
    for n in 1..=WIDGET_LOAD_CONCURRENCY + 1 {
        let ready = card(html, &format!("Card {n}"));
        assert!(!ready.contains("data-state="), "{ready}");
        assert!(ready.contains(">7<"), "{ready}");
    }
}

/// 一块卡片要比缺省期限多用一半时间，页面把自己的期限放宽到缺省的两倍。
struct Patient;

impl DashboardContract for Patient {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn load_timeout() -> Duration {
        WIDGET_LOAD_TIMEOUT * 2
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new().widget(paced("Monthly", WIDGET_LOAD_TIMEOUT * 3 / 2))
    }
}

#[tokio::test(start_paused = true)]
async fn a_dashboard_can_give_its_cards_a_longer_load_timeout() {
    let runtime = runtime_with(|| Patient, open());
    let page = runtime
        .mount("/admin", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let monthly = card(page.html.__rendered(), "Monthly");
    assert!(!monthly.contains("data-state="), "{monthly}");
    assert!(monthly.contains(">7<"), "{monthly}");
}

/// 取数一直不返回、记下自己被调用过的卡片。
struct Hung(Arc<AtomicUsize>);

impl DashboardWidget for Hung {
    type Data = ();
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<()>, ResourceError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        std::future::pending().await
    }

    fn build(&self, _data: Option<&()>) -> StatWidget {
        StatWidget::make().heading("Hung")
    }
}

/// 五波卡片全部卡住：逐卡期限累加是 25 秒，超过 Livecell 缺省的 20 秒 `command_timeout`。
struct Frozen(Arc<AtomicUsize>);

impl DashboardContract for Frozen {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn widgets(&self) -> DashboardWidgets {
        (0..WIDGET_LOAD_CONCURRENCY * 5).fold(DashboardWidgets::new(), |widgets, _| {
            widgets.widget(Hung(self.0.clone()))
        })
    }
}

/// 整轮到期时还没开始的卡片不再取数，mount 在 `command_timeout` 之前出页，全部卡片显示加载超时；
/// 只有整轮期限之内开始的两波（缺省 10 秒 ÷ 5 秒）调用过 `load`。
#[tokio::test(start_paused = true)]
async fn a_round_of_stuck_cards_ends_at_the_round_timeout_and_the_page_still_opens() {
    assert_eq!(WIDGET_ROUND_TIMEOUT, WIDGET_LOAD_TIMEOUT * 2);
    let started = Arc::new(AtomicUsize::new(0));
    let source = started.clone();
    let runtime = runtime_with(move || Frozen(source.clone()), open());
    let page = runtime
        .mount("/admin", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = page.html.__rendered();
    assert_eq!(
        html.matches("Loading timed out").count(),
        WIDGET_LOAD_CONCURRENCY * 5,
        "{html}"
    );
    assert_eq!(started.load(Ordering::SeqCst), WIDGET_LOAD_CONCURRENCY * 2);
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

fn counted(gauge: &Gauge) -> DashboardWidgets {
    (0..WIDGET_LOAD_CONCURRENCY * 3).fold(DashboardWidgets::new(), |widgets, _| {
        widgets.widget(Counted(gauge.clone()))
    })
}

struct Crowd(Gauge);

impl DashboardContract for Crowd {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn widgets(&self) -> DashboardWidgets {
        counted(&self.0)
    }
}

/// 同一组卡片，页面把并发上限降到 1。
struct SingleFile(Gauge);

impl DashboardContract for SingleFile {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn load_concurrency() -> usize {
        1
    }

    fn widgets(&self) -> DashboardWidgets {
        counted(&self.0)
    }
}

#[tokio::test]
async fn card_loads_stay_within_the_concurrency_limit() {
    let crowd = Gauge::default();
    let source = crowd.clone();
    let runtime = runtime_with(move || Crowd(source.clone()), open());
    let viewer = Viewer::authenticated("alice");
    runtime.mount("/admin", None, viewer.clone()).await.unwrap();
    assert_eq!(
        crowd.done.load(Ordering::SeqCst),
        WIDGET_LOAD_CONCURRENCY * 3
    );
    assert_eq!(crowd.peak.load(Ordering::SeqCst), WIDGET_LOAD_CONCURRENCY);

    let single = Gauge::default();
    let source = single.clone();
    let runtime = runtime_with(move || SingleFile(source.clone()), open());
    runtime.mount("/admin", None, viewer).await.unwrap();
    assert_eq!(
        single.done.load(Ordering::SeqCst),
        WIDGET_LOAD_CONCURRENCY * 3
    );
    assert_eq!(single.peak.load(Ordering::SeqCst), 1);
}

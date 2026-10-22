//! 进入页面时首屏不等取数：全部卡片先显示加载中，取完的卡片逐块填入，慢卡片不拖住已取完的卡片。

use super::{card, connected, open, opened, pushed, reading, runtime_with, Reading};
use crate::dashboard::{DashboardContract, DashboardWidget, DashboardWidgets, WidgetData};
use crate::ResourceError;
use kxed_livecell_sdui::{PageLanguage, Stat, StatWidget, Viewer};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// 用例放行之前取不完的卡片。
struct Gated(Arc<Semaphore>);

impl DashboardWidget for Gated {
    type Data = f64;
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<f64>, ResourceError> {
        self.0.acquire().await.expect("gate stays open").forget();
        Ok(WidgetData::new(5.0))
    }

    fn build(&self, total: Option<&f64>) -> StatWidget {
        let card = StatWidget::make().heading("Backlog");
        match total {
            Some(total) => card.stat(Stat::number("Total", *total).currency("¥")),
            None => card,
        }
    }
}

struct Staged(Reading, Arc<Semaphore>);

impl DashboardContract for Staged {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn widgets(&self) -> DashboardWidgets {
        DashboardWidgets::new()
            .widget(self.0.clone())
            .widget(Gated(Arc::clone(&self.1)))
    }
}

fn loading(html: &str, heading: &str) -> bool {
    card(html, heading).contains("data-state=\"loading\"")
}

#[tokio::test]
async fn the_dashboard_first_screen_shows_loading_cards_and_fills_each_in_as_it_loads() {
    let revenue = reading("Revenue", Ok(WidgetData::new(10.0)));
    let gate = Arc::new(Semaphore::new(0));
    let source = (revenue.clone(), Arc::clone(&gate));
    let runtime = runtime_with(
        move || Staged(source.0.clone(), Arc::clone(&source.1)),
        open(),
    );
    let viewer = Viewer::authenticated("alice");
    let page = runtime.mount("/admin", None, viewer.clone()).await.unwrap();
    let first = page.html.__rendered();
    assert!(
        loading(first, "Revenue") && loading(first, "Backlog"),
        "{first}"
    );
    assert!(!first.contains('¥'), "{first}");

    let (mut html, mut connection) = connected(&runtime, &page, &viewer).await;
    while loading(&html, "Revenue") {
        html = pushed(&mut connection).await;
    }
    assert!(card(&html, "Revenue").contains(">¥10.00<"), "{html}");
    assert!(
        loading(&html, "Backlog"),
        "the slow card is still loading: {html}"
    );

    gate.add_permits(1);
    let html = pushed(&mut connection).await;
    assert!(!loading(&html, "Backlog"), "{html}");
    assert!(card(&html, "Backlog").contains(">¥5.00<"), "{html}");
    assert!(card(&html, "Revenue").contains(">¥10.00<"), "{html}");
    assert_eq!(revenue.loads(), 1, "the first screen loads each card once");
}

/// 取数一直不返回的卡片。
struct Pending;

impl DashboardWidget for Pending {
    type Data = ();
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<()>, ResourceError> {
        std::future::pending().await
    }

    fn build(&self, _data: Option<&()>) -> StatWidget {
        StatWidget::make().heading("Pending")
    }
}

const STALLED_CARDS: usize = 12;

/// 比每页命令排队名额（8）多的卡片同时开始取数，在同一时刻一起到期。
struct Stalled;

impl DashboardContract for Stalled {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn load_concurrency() -> usize {
        STALLED_CARDS
    }

    fn widgets(&self) -> DashboardWidgets {
        (0..STALLED_CARDS).fold(DashboardWidgets::new(), |widgets, _| {
            widgets.widget(Pending)
        })
    }
}

/// 一轮里全部卡片同一时刻超时，结果一起排到页锁上，每一块都离开加载态。
#[tokio::test(start_paused = true)]
async fn every_dashboard_card_leaves_loading_when_a_whole_round_times_out_at_once() {
    let runtime = runtime_with(|| Stalled, open());
    let html = opened(&runtime).await;
    assert!(!html.contains("data-state=\"loading\""), "{html}");
    assert_eq!(
        html.matches("Loading timed out").count(),
        STALLED_CARDS,
        "{html}"
    );
    let stats = runtime.metrics_snapshot();
    assert_eq!(stats.async_load_drop_total, 0);
    assert_eq!(stats.command_busy_reject_total, 0);
}

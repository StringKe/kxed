//! 单块卡片的状态：加载、无数据、读取失败与过期各自可辨，同一组里其他卡片照常显示读数。

use crate::widgets::{ChartKind, ChartSeries, ChartWidget, Stat, StatWidget, Widgets};
use crate::ViewState;

fn revenue() -> StatWidget {
    StatWidget::make()
        .heading("Revenue")
        .stat(Stat::make("Total", "$ 0.00"))
}

fn card<'a>(markup: &'a str, heading: &str) -> &'a str {
    let at = markup
        .find(&format!(">{heading}</h3>"))
        .expect("card heading");
    let start = markup[..at].rfind("<section").expect("card start");
    let end = at + markup[at..].find("</section>").expect("card end");
    &markup[start..end]
}

#[test]
fn each_card_states_loading_empty_and_failure_without_affecting_its_neighbours() {
    let markup = Widgets::make()
        .widget(revenue())
        .widget(
            StatWidget::make()
                .heading("Orders")
                .stat(Stat::make("Total", "12"))
                .state(ViewState::Loading),
        )
        .widget(
            ChartWidget::make(ChartKind::Line)
                .heading("Trend")
                .series(ChartSeries::new("Revenue", vec![1.0, 2.0]))
                .state(ViewState::Empty),
        )
        .widget(
            StatWidget::make()
                .heading("Refunds")
                .stat(Stat::make("Total", "3"))
                .state(ViewState::Error("Refunds are unavailable".into())),
        )
        .render()
        .into_string();

    let ready = card(&markup, "Revenue");
    assert!(ready.contains("$ 0.00"), "{ready}");
    assert!(!ready.contains("data-state="), "{ready}");

    let loading = card(&markup, "Orders");
    assert!(loading.contains("data-state=\"loading\""), "{loading}");
    assert!(loading.contains("aria-busy=\"true\""), "{loading}");
    assert!(loading.contains("role=\"status\""), "{loading}");
    assert!(!loading.contains(">12<"), "{loading}");

    let empty = card(&markup, "Trend");
    assert!(empty.contains("data-state=\"empty\""), "{empty}");
    assert!(empty.contains("No data"), "{empty}");
    assert!(!empty.contains("<svg"), "{empty}");

    let failed = card(&markup, "Refunds");
    assert!(failed.contains("data-state=\"error\""), "{failed}");
    assert!(failed.contains("role=\"alert\""), "{failed}");
    assert!(failed.contains("Refunds are unavailable"), "{failed}");
}

#[test]
fn the_footer_tells_when_the_reading_was_taken_and_whether_it_is_stale() {
    let fresh = revenue().updated_at("10:42").render().into_string();
    assert!(fresh.contains("class=\"kxed-widget-footer\""), "{fresh}");
    assert!(fresh.contains("Updated 10:42"), "{fresh}");
    assert!(!fresh.contains("data-kxed-stale"), "{fresh}");

    let stale = revenue()
        .updated_at("10:42")
        .stale(true)
        .render()
        .into_string();
    assert!(stale.contains("data-kxed-stale=\"true\""), "{stale}");
    assert!(
        stale.contains("May be out of date; updated 10:42"),
        "{stale}"
    );
    assert!(stale.contains("$ 0.00"), "{stale}");

    let plain = revenue().render().into_string();
    assert!(!plain.contains("kxed-widget-footer"), "{plain}");
}

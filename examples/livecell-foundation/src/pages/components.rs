//! 组件页：Rating 的整星、半星、清零与只读展示，PinInput 的数字与字母数字格，DatePicker 月历的三个档位，
//! 以及一组非就绪的 widget 卡片（加载中、暂无数据、读取失败、无权、不存在与过期读数），浏览器回归据此核对可访问名与状态。

use kxed::plugins::livecell::elements::{HtmlH1, HtmlH2, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    ComponentEvent, DatePicker, EventCtx, Html, LiveComponent, LiveError, LiveResult, PinInput,
    Rating, RenderCtx, SchemaRender, Size, Stat, StatWidget, ViewState, Widgets,
};
use kxed::serde_json::{json, Value};
use std::time::{Duration, UNIX_EPOCH};

/// 字段的服务端镜像，写进 `#component-state` 供浏览器回归核对回传的取值。
pub struct ComponentsPage {
    form: Value,
}

impl Default for ComponentsPage {
    fn default() -> Self {
        Self { form: json!({}) }
    }
}

impl LiveComponent for ComponentsPage {
    fn title(&self) -> Option<String> {
        Some("Components".to_string())
    }

    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        let Some(field) = event.target.strip_prefix("field:") else {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        };
        self.form[field] = event.payload["value"].clone();
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Components")))
            .child(heading("Rating"))
            .child(ctx.render(Rating::make("score").label("Score").live()))
            .child(
                ctx.render(
                    Rating::make("half")
                        .label("Half stars")
                        .allow_half()
                        .allow_clear()
                        .value("2.5")
                        .live(),
                ),
            )
            .child(
                ctx.render(
                    Rating::make("average")
                        .label("Average rating")
                        .value("4")
                        .readonly(),
                ),
            )
            .child(heading("Pin input"))
            .child(ctx.render(PinInput::make("code").label("Verification code").length(6)))
            .child(ctx.render(PinInput::make("voucher").label("Voucher").alphanumeric()))
            .child(heading("Date picker sizes"))
            .child(ctx.render(due("due_sm", "Due (small)", Size::Sm)))
            .child(ctx.render(due("due_md", "Due (medium)", Size::Md)))
            .child(ctx.render(due("due_lg", "Due (large)", Size::Lg)))
            .child(heading("Widget states"))
            .child(ctx.render(states()))
            .child(super::state_dump("component-state", &self.form))
            .to_html()
    }
}

fn heading(text: &str) -> Html {
    HtmlH2::new().child(Html::text(text)).to_html()
}

/// 服务端月历的三个档位：月历的标题、导航按钮与日期格子随字段档位取高度。
fn due(name: &str, label: &str, size: Size) -> DatePicker {
    DatePicker::make(name)
        .label(label)
        .calendar()
        .size(size)
        .live()
}

/// 每块卡片一种状态，标题与页脚照常显示，读数只在就绪与过期两块里出现。过期读数的取数时刻固定在
/// 2026-10-19 10:42 UTC，浏览器回归按指定时区核对页脚改写后的本地时间。
fn states() -> Widgets {
    let card = |title: &'static str, value: &'static str| {
        StatWidget::make()
            .heading(title)
            .stat(Stat::make("Total", value))
    };
    Widgets::make()
        .widget(card("Pending payouts", "12").state(ViewState::Loading))
        .widget(card("Refunds", "0").state(ViewState::Empty))
        .widget(
            card("Settlements", "3").state(ViewState::Error("Settlements are unavailable".into())),
        )
        .widget(card("Payroll", "8").state(ViewState::Forbidden))
        .widget(card("Archived orders", "5").state(ViewState::NotFound))
        .widget(
            card("Daily revenue", "$1,380.00")
                .updated_at(UNIX_EPOCH + Duration::from_secs(1_792_406_520))
                .stale(true),
        )
}

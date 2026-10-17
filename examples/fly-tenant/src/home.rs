//! Panel 首页 `/t/{tenant}`：订单列表结果页的「返回上一级」指向这里，它必须是已注册的页面。

use crate::i18n::MESSAGES;
use kxed::plugins::livecell::elements::{HtmlP, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{Html, LiveComponent, LiveResult, MountCtx, RenderCtx};

#[derive(Default)]
pub struct Home {
    title: String,
}

impl LiveComponent for Home {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.title = MESSAGES.text(ctx.locale(), "order-brand");
        Ok(())
    }

    fn title(&self) -> Option<String> {
        Some(self.title.clone())
    }

    fn heading(&self) -> Option<String> {
        Some(self.title.clone())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlP::new().child(Html::text(&MESSAGES.text(ctx.locale(), "order-home-hint"))))
            .to_html()
    }
}

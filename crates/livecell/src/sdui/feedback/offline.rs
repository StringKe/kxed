//! OfflineNotice：已建立的连接断开后由 runtime 显示的断线提示条（`data-livecell-offline`），首屏隐藏，重连握手完成后收起；内容是一条通栏 warning Alert，固定在视口底部。

use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponentExt, StateAttrs};
use crate::sdui::{Alert, AttrBag, AttrBagExt, RenderSsr, stylesheet};

pub struct OfflineNotice {
    title: Closure<String>,
    description: Closure<String>,
}

impl OfflineNotice {
    /// 缺省文案是 `sdui-offline` 与 `sdui-offline-detail`，按 page locale 解析。
    pub fn make() -> Self {
        Self {
            title: crate::sdui::i18n::msg("sdui-offline"),
            description: crate::sdui::i18n::msg("sdui-offline-detail"),
        }
    }

    pub fn title(mut self, title: impl IntoClosure<String>) -> Self {
        self.title = title.into_closure();
        self
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = description.into_closure();
        self
    }

    fn view<'a>(&'a self, ctx: &'a ClosureCtx<'_>) -> impl RenderSsr + 'a {
        let mut attrs = AttrBag::new().class("kxed-offline-notice");
        for (name, value) in StateAttrs::offline().pairs() {
            attrs = attrs.attr(name, value);
        }
        let alert = Alert::warning(self.title.get(ctx))
            .description(self.description.get(ctx))
            .banner();
        let body = crate::view! {
            <div hidden aria-hidden="true" ..attrs>{alert.view_in(ctx)}</div>
        };
        (body, stylesheet(super::offline_style()))
    }
}

crate::sdui::schema::impl_schema_render!(view OfflineNotice);

//! 整行点击行为：标题列承接的链接或 wire 动作。

use crate::sdui::panel::{RouteSkeleton, declare_skeleton};
use crate::sdui::schema::ElementKind;
use crate::sdui::table::inline::{EMPTY_LINK, inline_button_attrs};
use crate::sdui::{AttrBag, AttrBagExt, RenderSink, RenderSsr};
use serde_json::Value;

/// 整行点击行为。URL 优先于动作：能写成地址的行为要保持可分享、可回退、可粘贴。
#[derive(Clone, Debug, Default)]
pub struct RecordLink {
    url: Option<String>,
    action: Option<String>,
    params: Option<String>,
    open_in_new_tab: bool,
    skeleton: Option<RouteSkeleton>,
    row: bool,
}

impl RecordLink {
    /// 标成整行的入口：浏览器在点到行内非交互区域时触发它（`web/src/components/table/table-row-link.ts`）。
    pub(crate) fn for_row(mut self) -> Self {
        self.row = true;
        self
    }

    pub(crate) fn with_skeleton(mut self, skeleton: Option<RouteSkeleton>) -> Self {
        self.skeleton = skeleton;
        self
    }

    /// URL 走与列 `url` 相同的 scheme 白名单，被拒时这一行退回没有整行行为。
    pub fn url(url: &str, open_in_new_tab: bool) -> Self {
        Self {
            url: crate::sdui::url::is_safe_href(url).then(|| url.to_string()),
            action: None,
            params: None,
            open_in_new_tab,
            skeleton: None,
            row: false,
        }
    }

    /// 一次 wire 动作，参数通常是这一行的主键。
    pub fn action(action: impl Into<String>, params: &[Value]) -> Self {
        Self {
            url: None,
            action: Some(action.into()),
            params: serde_json::to_string(params).ok(),
            open_in_new_tab: false,
            skeleton: None,
            row: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.url.is_none() && self.action.is_none()
    }

    pub fn wrap(&self, content: impl RenderSsr, sink: &mut RenderSink<'_>) {
        self.wrap_named(None, content, sink);
    }

    /// `name` 是空值占位的链接或按钮的可访问名，这时点击区铺满整格；内容自己读得出名称时传 `None`。
    pub(super) fn wrap_named(
        &self,
        name: Option<&str>,
        content: impl RenderSsr,
        sink: &mut RenderSink<'_>,
    ) {
        let named = |attrs: AttrBag| {
            let attrs = match name {
                Some(name) => attrs.class(EMPTY_LINK).aria("label", name),
                None => attrs,
            };
            if self.row {
                attrs.data("kxed-row-link", "")
            } else {
                attrs
            }
        };
        if let Some(url) = &self.url {
            let attrs = named(AttrBag::new().class(ElementKind::LINK.default_classes()));
            let attrs = if self.open_in_new_tab {
                attrs
                    .attr("href", url)
                    .attr("target", "_blank")
                    .attr("rel", "noopener noreferrer")
            } else {
                declare_skeleton(attrs, self.skeleton.as_ref())
                    .data("livecell-navigate", "")
                    .attr("href", url)
            };
            let body = crate::Lazy::new(|s: &mut RenderSink<'_>| content.render_to(s));
            sink.render(crate::view! {
                <a ..&attrs>{&body}</a>
            });
            return;
        }
        let Some(action) = &self.action else {
            content.render_to(sink);
            return;
        };
        let attrs = named(inline_button_attrs())
            .data("livecell-click", action)
            .data("livecell-params", self.params.clone().unwrap_or_default());
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| content.render_to(s));
        sink.render(crate::view! {
            <button ..&attrs>{&body}</button>
        });
    }
}

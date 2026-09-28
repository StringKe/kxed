//! EmptyState：没有数据时的占位，对标 Ant Empty 与 Mantine EmptyState。只陈述「这里没有内容」
//! 与下一步能做什么，不渲染虚构数据；`simple` 形态用于表格单元、下拉面板这类狭小位置。

use super::feedback_style;
use crate::schema::{Closure, ClosureCtx, IntoClosure, IntoSchema, SchemaComponent, SchemaSource};
use crate::{Html, HtmlDiv, HtmlElement, HtmlP, ToHtml};

pub struct EmptyState {
    title: Option<Closure<String>>,
    description: Closure<String>,
    icon: Option<Closure<Html>>,
    actions: Option<SchemaSource>,
    simple: bool,
}

impl Default for EmptyState {
    fn default() -> Self {
        Self::make()
    }
}

impl EmptyState {
    pub fn make() -> Self {
        Self {
            title: None,
            description: Closure::value("No data".to_string()),
            icon: None,
            actions: None,
            simple: false,
        }
    }

    pub fn title(mut self, title: impl IntoClosure<String>) -> Self {
        self.title = Some(title.into_closure());
        self
    }

    /// 说明文字，默认 `No data`。
    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = description.into_closure();
        self
    }

    /// 替换默认的空盒图形。
    pub fn icon(mut self, icon: impl IntoClosure<Html>) -> Self {
        self.icon = Some(icon.into_closure());
        self
    }

    /// 空态下的动作，例如新建第一条记录或清除筛选。
    pub fn actions(mut self, schema: impl IntoSchema) -> Self {
        self.actions = Some(schema.into_schema());
        self
    }

    /// 紧凑形态：小图形、单行文字，不渲染标题。
    pub fn simple(mut self) -> Self {
        self.simple = true;
        self
    }

    pub fn render(&self) -> Html {
        self.render_schema(&ClosureCtx::empty())
    }
}

impl SchemaComponent for EmptyState {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let icon = self
            .icon
            .as_ref()
            .map_or_else(tray, |icon| icon.get(context));
        let mut root = HtmlDiv::new().class("kxed-empty").child(
            HtmlDiv::new()
                .class("kxed-empty-icon")
                .aria("hidden", "true")
                .child(icon),
        );
        if self.simple {
            root = root.class("kxed-empty-simple");
        } else if let Some(title) = &self.title {
            root = root.child(
                HtmlP::new()
                    .class("kxed-empty-title")
                    .child(Html::text(&title.get(context))),
            );
        }
        let description = self.description.get(context);
        if !description.is_empty() {
            root = root.child(
                HtmlP::new()
                    .class("kxed-empty-description")
                    .child(Html::text(&description)),
            );
        }
        if let Some(actions) = &self.actions {
            root = root.child(
                HtmlDiv::new()
                    .class("kxed-empty-actions")
                    .child(actions.get(context).render(context)),
            );
        }
        root.to_html().style(feedback_style())
    }
}

/// 默认图形：一个敞口的空盒，线条取 `currentcolor`，深浅色主题下都跟随正文弱化色。
fn tray() -> Html {
    HtmlElement::new("svg")
        .attr("xmlns", "http://www.w3.org/2000/svg")
        .attr("viewBox", "0 0 64 48")
        .attr("fill", "none")
        .attr("stroke", "currentcolor")
        .attr("stroke-width", "2")
        .attr("stroke-linejoin", "round")
        .child(HtmlElement::new("path").attr("d", "M8 26 L16 8 H48 L56 26 V42 H8 Z"))
        .child(HtmlElement::new("path").attr("d", "M8 26 H22 L25 32 H39 L42 26 H56"))
        .to_html()
}

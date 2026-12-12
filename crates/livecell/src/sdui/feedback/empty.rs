//! EmptyState：没有数据时的占位。只陈述「这里没有内容」与下一步能做什么，不渲染虚构数据；`simple` 形态用于表格单元、下拉面板这类狭小位置。

use super::feedback_style;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, IntoSchema, SchemaSource};
use crate::sdui::{push_style, write_el, AttrBag, AttrBagExt, PreEscaped, RenderSink};

pub struct EmptyState {
    title: Option<Closure<String>>,
    description: Closure<String>,
    icon: Option<Closure<PreEscaped<String>>>,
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
            description: crate::sdui::i18n::msg("sdui-no-data"),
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
    pub fn icon(mut self, icon: impl IntoClosure<PreEscaped<String>>) -> Self {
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

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let mut attrs = AttrBag::new().class("kxed-empty");
        if self.simple {
            attrs = attrs.class("kxed-empty-simple");
        }
        write_el(sink, "div", &attrs, |s| {
            let icon = self.icon.as_ref().map_or_else(tray, |icon| icon.get(ctx));
            let icon_attrs = AttrBag::new()
                .class("kxed-empty-icon")
                .aria("hidden", "true");
            write_el(s, "div", &icon_attrs, |s2| s2.buf.push_raw(&icon.0));
            if !self.simple {
                if let Some(title) = &self.title {
                    let title_attrs = AttrBag::new().class("kxed-empty-title");
                    let title = title.get(ctx);
                    write_el(s, "p", &title_attrs, |s2| s2.buf.push_escaped(&title));
                }
            }
            let description = self.description.get(ctx);
            if !description.is_empty() {
                let desc_attrs = AttrBag::new().class("kxed-empty-description");
                write_el(s, "p", &desc_attrs, |s2| s2.buf.push_escaped(&description));
            }
            if let Some(actions) = &self.actions {
                let actions_attrs = AttrBag::new().class("kxed-empty-actions");
                write_el(s, "div", &actions_attrs, |s2| {
                    actions.get(ctx).render(ctx, s2);
                });
            }
        });
        push_style(sink, feedback_style());
    }
}

crate::sdui::schema::impl_schema_render!(EmptyState);

/// 默认图形：一个敞口的空盒，线条取 `currentcolor`，深浅色主题下都跟随正文弱化色。
pub(crate) fn tray() -> PreEscaped<String> {
    PreEscaped(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 48\" fill=\"none\" stroke=\"currentcolor\" stroke-width=\"2\" stroke-linejoin=\"round\"><path d=\"M8 26 L16 8 H48 L56 26 V42 H8 Z\"></path><path d=\"M8 26 H22 L25 32 H39 L42 26 H56\"></path></svg>".to_owned(),
    )
}

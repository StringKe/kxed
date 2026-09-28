//! Spoiler：把长内容折到固定高度，按钮展开与收起。开合是 Alpine 局部状态，
//! 内容始终完整在 DOM 里，读屏软件与页内搜索不受折叠影响；内容没有超出高度时不显示按钮。

use super::display_style;
use super::length::css_length;
use crate::layouts::token;
use crate::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaSource,
};
use crate::{Html, HtmlButton, HtmlDiv, ToHtml};

const DEFAULT_MAX_HEIGHT: &str = "6rem";

pub struct Spoiler {
    key: String,
    content: Option<Closure<Html>>,
    schema: SchemaSource,
    max_height: String,
    expanded: Closure<bool>,
    show_label: Closure<String>,
    hide_label: Closure<String>,
}

impl Spoiler {
    /// `key` 生成内容区的 DOM id，按钮的 `aria-controls` 指向它；同页多个 Spoiler 要各用一个。
    pub fn make(key: impl Into<String>) -> Self {
        Self {
            key: token(&key.into(), "spoiler"),
            content: None,
            schema: Schema::new().into_schema(),
            max_height: DEFAULT_MAX_HEIGHT.to_string(),
            expanded: Closure::value(false),
            show_label: Closure::value("Show more".to_string()),
            hide_label: Closure::value("Show less".to_string()),
        }
    }

    pub fn content(mut self, content: impl IntoClosure<Html>) -> Self {
        self.content = Some(content.into_closure());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    /// 折叠时的最大高度。只接受「数字加单位」的 CSS 长度，其余取值退回 6rem。
    pub fn max_height(mut self, height: impl Into<String>) -> Self {
        let height = height.into();
        self.max_height = css_length(&height)
            .unwrap_or(DEFAULT_MAX_HEIGHT)
            .to_string();
        self
    }

    /// 首屏是否展开。
    pub fn expanded(mut self, expanded: impl IntoClosure<bool>) -> Self {
        self.expanded = expanded.into_closure();
        self
    }

    pub fn show_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.show_label = label.into_closure();
        self
    }

    pub fn hide_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.hide_label = label.into_closure();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let open = self.expanded.get(ctx);
        let body_id = format!("{}-spoiler", self.key);
        let show = self.show_label.get(ctx);
        let hide = self.hide_label.get(ctx);
        let mut body = HtmlDiv::new()
            .id(&body_id)
            .class("kxed-spoiler-body")
            .attr("x-ref", "body")
            .attr("x-bind:class", "open ? '' : 'kxed-spoiler-clipped'")
            .child(self.schema.get(ctx).render(ctx));
        if !open {
            body = body.class("kxed-spoiler-clipped");
        }
        if let Some(content) = &self.content {
            body = body.child(content.get(ctx));
        }
        let labels = serde_json::to_string(&[&show, &hide]).expect("labels serialize");
        let toggle = HtmlButton::new()
            .r#type("button")
            .class("kxed-spoiler-toggle")
            .aria("controls", &body_id)
            .aria("expanded", open.to_string())
            .attr("x-show", "overflow || open")
            .attr("x-bind:aria-expanded", "open.toString()")
            .attr("x-on:click", "open = !open")
            .attr("x-text", format!("open ? {labels}[1] : {labels}[0]"))
            .child(Html::text(if open { &hide } else { &show }));
        HtmlDiv::new()
            .class("kxed-spoiler")
            .attr("style", format!("--kxed-spoiler-max:{}", self.max_height))
            .attr("x-data", format!("{{open:{open},overflow:true}}"))
            .attr("x-init", "$nextTick(() => { overflow = open || $refs.body.scrollHeight > $refs.body.clientHeight + 1 })")
            .child(body)
            .child(toggle)
            .to_html()
            .style(display_style())
    }
}

impl SchemaComponent for Spoiler {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render_with_context(context)
    }
}

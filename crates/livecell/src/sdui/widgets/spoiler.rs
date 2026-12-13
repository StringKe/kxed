//! Spoiler：把长内容折到固定高度，按钮展开与收起。开合是 Alpine 局部状态，内容始终完整在 DOM 里，读屏软件与页内搜索不受折叠影响；内容没有超出高度时不显示按钮。

use super::display_style;
use super::length::css_length;
use crate::sdui::layouts::token;
use crate::sdui::schema::{
    Closure, ClosureCtx, IntoClosure, IntoSchema, Schema, SchemaComponent, SchemaNode, SchemaSource,
};
use crate::sdui::{push_style, RenderSink};

const DEFAULT_MAX_HEIGHT: &str = "6rem";

pub struct Spoiler {
    key: String,
    content: Option<SchemaNode>,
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
            show_label: crate::sdui::i18n::msg("sdui-spoiler-show"),
            hide_label: crate::sdui::i18n::msg("sdui-spoiler-hide"),
        }
    }

    pub fn content(mut self, content: impl SchemaComponent) -> Self {
        self.content = Some(SchemaNode::component(content));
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

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_sdui_components(sink);
        let open = self.expanded.get(ctx);
        let body_id = format!("{}-spoiler", self.key);
        let show = self.show_label.get(ctx);
        let hide = self.hide_label.get(ctx);
        let labels = serde_json::to_string(&[&show, &hide]).expect("labels serialize");

        let style = format!("--kxed-spoiler-max:{}", self.max_height);
        let x_data = format!(
            "kxedSpoiler({{open: {}}})",
            if open { "true" } else { "false" }
        );
        let body_class = if open {
            "kxed-spoiler-body"
        } else {
            "kxed-spoiler-body kxed-spoiler-clipped"
        };
        let aria_expanded = if open { "true" } else { "false" };
        let x_text = format!("open ? {labels}[1] : {labels}[0]");
        let button_text = if open { hide.as_str() } else { show.as_str() };
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            self.schema.get(ctx).render(ctx, s);
            if let Some(content) = &self.content {
                content.render_schema(ctx, s);
            }
        });

        sink.render(crate::view! {
            <div class="kxed-spoiler" style={&style} x-data={&x_data}>
                <div
                    id={&body_id}
                    class={body_class}
                    x-ref="body"
                    x-bind:class="{'kxed-spoiler-clipped': !open}"
                >
                    {&body}
                </div>
                <button
                    type="button"
                    class="kxed-spoiler-toggle"
                    aria-controls={&body_id}
                    aria-expanded={aria_expanded}
                    x-show="overflow || open"
                    x-bind:aria-expanded="open ? 'true' : 'false'"
                    x-on:click="open = !open"
                    x-text={&x_text}
                >
                    {button_text}
                </button>
            </div>
        });
        push_style(sink, display_style());
    }
}

crate::sdui::schema::impl_schema_render!(Spoiler);

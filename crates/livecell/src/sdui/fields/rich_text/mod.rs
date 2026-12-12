//! 富文本字段。编辑能力来自 Trix，服务端只声明工具栏、DOM 契约与值的去处。
//! `.kxed-rich-text-editor` 容器包住承载值的 hidden input、`<trix-toolbar>` 与 `<trix-editor>`，Trix 从 hidden input 读初值，也把每次变更写回它的 value。

mod control;
mod tool;
mod toolbar;

#[cfg(test)]
mod tests;

pub use tool::{RichTextTool, RichTextToolGroup};

use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{view, Assets, AttrBag, AttrBagExt, Lazy, RenderSink};

/// 富文本字段。Trix 产出的 HTML 来自浏览器，是不可信输入：提交面先经 `sanitize_html` 白名单清洗，白名单取自 Trix 工具栏实际产出的元素；展示时用 `TextEntry::html`，它按同一白名单再清洗一次。
pub struct RichText {
    pub(super) field: Field,
    value: Closure<String>,
    tools: Vec<RichTextTool>,
    link_label: Closure<String>,
    unlink_label: Closure<String>,
    url_label: Closure<String>,
    url_placeholder: Closure<String>,
}

impl RichText {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::RICH_TEXT);
        field.assets = Assets::default()
            .styles([crate::sdui::style!(file: "assets/richtext.css")])
            .scripts([crate::sdui::script!(file: "assets/vendor/trix.umd.min.js")]);
        field.wrapper_data = Closure::value(control::SCOPE.to_string());
        field.dehydrate.sanitize_html = true;
        Self {
            field,
            value: Closure::value(String::new()),
            tools: RichTextTool::DEFAULT.to_vec(),
            link_label: crate::sdui::i18n::msg("sdui-richtext-link"),
            unlink_label: crate::sdui::i18n::msg("sdui-richtext-unlink"),
            url_label: crate::sdui::i18n::msg("sdui-richtext-url"),
            url_placeholder: Closure::value("https://".to_string()),
        }
    }

    /// 编辑区初值。它按不可信输入对待：只进 hidden input 的 `value` 属性并转义，因此把用户上次提交的内容原样传回来不会在页面上变成可执行标记。
    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    /// 工具栏按钮集合，顺序即渲染顺序。传空切片得到一条没有按钮的工具栏，键盘快捷键仍由 Trix 自己处理，只是没有可点的入口。
    pub fn toolbar(mut self, tools: &[RichTextTool]) -> Self {
        self.tools = tools.to_vec();
        self
    }

    /// 链接对话框的确认按钮文案。
    pub fn link_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.link_label = label.into_closure();
        self
    }

    /// 链接对话框的取消链接按钮文案。
    pub fn unlink_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.unlink_label = label.into_closure();
        self
    }

    /// 链接对话框输入框的无障碍名称。
    pub fn url_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.url_label = label.into_closure();
        self
    }

    /// 链接对话框输入框的 placeholder。
    pub fn url_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.url_placeholder = placeholder.into_closure();
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let (control_html, control_assets) = crate::sdui::render_with_assets(|s| {
            let ctx = prepared.ctx();
            let ids = control::Ids::new(&prepared.name);
            let toolbar = toolbar::Toolbar {
                id: &ids.toolbar,
                tools: &self.tools,
                disabled: !self.field.is_interactive(&ctx),
                link_label: self.link_label.get(&ctx),
                unlink_label: self.unlink_label.get(&ctx),
                url_label: self.url_label.get(&ctx),
                url_placeholder: self.url_placeholder.get(&ctx),
                ctx: &ctx,
            };
            let attrs = AttrBag::new()
                .class(ElementKind::RICH_TEXT_EDITOR.default_classes())
                .data("livecell-key", format!("rich-text:{}", prepared.name))
                .attr("x-on:trix-change", "sync()");
            let prepared_ref = &prepared;
            let ids_ref = &ids;
            let toolbar_ref = &toolbar;
            let ctx_ref = &ctx;
            let value_ref = value.as_str();
            s.render(view! {
                <div ..attrs>
                    {Lazy::new(|s| control::render_value_input(prepared_ref, ids_ref, value_ref, s))}
                    {Lazy::new(|s| toolbar::render(toolbar_ref, s))}
                    {Lazy::new(|s| control::render_editor(prepared_ref, ctx_ref, ids_ref, s))}
                </div>
            });
        });
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                s.buf.push_raw(&control_html);
                s.merge_assets(&control_assets);
            }),
            FieldChrome::Group,
            None,
            sink,
        );
    }
}

field_builders!(RichText);

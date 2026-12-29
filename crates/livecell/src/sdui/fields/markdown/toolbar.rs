//! 工具栏按钮。按钮只在 `data-kxed-md-*` 里声明插入什么标记与怎么插入，改写 textarea 由字段外壳上的 `kxedMarkdown` 完成。

use crate::sdui::i18n::msg;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, Tooltip, render_to_string, view};

/// 插入方式，取值与 runtime `kxedMarkdown` 的 mode 分支一一对应：`Wrap` 包裹选区，`Line` 给选中的每一行加前缀，`Block` 让前后标记各占一行。
#[derive(Clone, Copy)]
enum Insert {
    Wrap,
    Line,
    Block,
}

impl Insert {
    fn mode(self) -> &'static str {
        match self {
            Self::Wrap => "wrap",
            Self::Line => "line",
            Self::Block => "block",
        }
    }
}

/// 一个工具栏按钮。`label` 是按钮上的可见文字，`title` 是完整名称，写进 aria-label 与悬停的 Tooltip，因为按钮文字通常是 B、I 这种缩写，屏幕阅读器需要完整名称。
#[derive(Clone)]
pub struct MarkdownButton {
    label: Closure<String>,
    title: Closure<String>,
    before: String,
    after: String,
    insert: Insert,
}

impl MarkdownButton {
    /// 包裹选区的按钮，例如 `**` 加粗；选区为空时光标停在两段标记之间。
    pub fn wrap(
        label: impl IntoClosure<String>,
        before: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        Self::new(label, before.into(), after.into(), Insert::Wrap)
    }

    /// 行前缀按钮，例如列表与引用；选中多行时逐行加前缀。
    pub fn line(label: impl IntoClosure<String>, prefix: impl Into<String>) -> Self {
        Self::new(label, prefix.into(), String::new(), Insert::Line)
    }

    /// 围栏按钮，前后标记各自独占一行，例如代码块。
    pub fn block(
        label: impl IntoClosure<String>,
        before: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        Self::new(label, before.into(), after.into(), Insert::Block)
    }

    /// 无障碍名称，默认与 label 相同。
    pub fn title(mut self, title: impl IntoClosure<String>) -> Self {
        self.title = title.into_closure();
        self
    }

    fn new(label: impl IntoClosure<String>, before: String, after: String, insert: Insert) -> Self {
        let label = label.into_closure();
        Self {
            title: label.clone(),
            label,
            before,
            after,
            insert,
        }
    }
}

impl MarkdownButton {
    pub fn bold() -> Self {
        Self::wrap("B", "**", "**").title(msg("sdui-markdown-bold"))
    }
    pub fn italic() -> Self {
        Self::wrap("I", "*", "*").title(msg("sdui-markdown-italic"))
    }
    pub fn strike() -> Self {
        Self::wrap("S", "~~", "~~").title(msg("sdui-markdown-strike"))
    }
    pub fn heading() -> Self {
        Self::line("H", "## ").title(msg("sdui-markdown-heading"))
    }
    pub fn link() -> Self {
        Self::wrap(msg("sdui-markdown-link"), "[", "](https://)").title(msg("sdui-markdown-link"))
    }
    pub fn code() -> Self {
        Self::wrap(msg("sdui-markdown-code-symbol"), "`", "`").title(msg("sdui-markdown-code"))
    }
    pub fn code_block() -> Self {
        Self::block(msg("sdui-markdown-code-block-symbol"), "```", "```")
            .title(msg("sdui-markdown-code-block"))
    }
    pub fn bullet_list() -> Self {
        Self::line(msg("sdui-markdown-bullet-symbol"), "- ").title(msg("sdui-markdown-bullet"))
    }
    pub fn ordered_list() -> Self {
        Self::line(msg("sdui-markdown-number-symbol"), "1. ").title(msg("sdui-markdown-number"))
    }
    pub fn blockquote() -> Self {
        Self::line(msg("sdui-markdown-quote-symbol"), "> ").title(msg("sdui-markdown-quote"))
    }

    /// 默认工具栏，覆盖不依赖附件上传与 undo 栈的那一组按钮。
    pub fn defaults() -> Vec<Self> {
        vec![
            Self::bold(),
            Self::italic(),
            Self::strike(),
            Self::heading(),
            Self::link(),
            Self::code(),
            Self::code_block(),
            Self::bullet_list(),
            Self::ordered_list(),
            Self::blockquote(),
        ]
    }

    /// mousedown 阻止默认行为是为了不让按钮抢走焦点：焦点一走，textarea 的选区在部分浏览器上会被折叠成光标，插入标记就落不到当前选区上。
    fn render(&self, locked: bool, key: String, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let title = self.title.get(ctx);
        let label = self.label.get(ctx);
        let mut attrs = AttrBag::new()
            .attr("type", "button")
            .aria("label", &title)
            .data("kxed-md-before", &self.before)
            .data("kxed-md-after", &self.after)
            .data("kxed-md-mode", self.insert.mode())
            .attr("x-on:mousedown.prevent", "")
            .attr("x-on:click", "insert($event)");
        if locked {
            attrs = attrs.boolean("disabled", true);
        }
        // 缩写按钮的完整名称与其他纯图标控件一样走 SDUI Tooltip；文字本身就是全名时不额外包裹 Tooltip。
        if title == label {
            sink.render(view! { <button ..attrs>{label.as_str()}</button> });
            return;
        }
        let button_html = render_to_string(|s| {
            s.render(view! { <button ..attrs>{label.as_str()}</button> });
        });
        Tooltip::raw_html(title, button_html)
            .key(key)
            .render_schema(ctx, sink);
    }
}

/// 说明的 id 按字段名与按钮序号区分：同页两个编辑器都有「Bold」时，`aria-describedby` 不会指到同一个 id。
pub(super) fn render(
    buttons: &[MarkdownButton],
    locked: bool,
    field: &str,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let class = ElementKind::MARKDOWN_TOOLBAR.default_classes();
    sink.render(view! {
        <div class=class role="toolbar">
            @for (index, button) in buttons.iter().enumerate() key=index {
                {Lazy::new(|s: &mut RenderSink<'_>| {
                    button.render(locked, format!("{field}-markdown-{index}"), ctx, s);
                })}
            }
        </div>
    });
}

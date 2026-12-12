//! CodeEditor 的渲染。行号列、Prism 高亮层与 textarea 三者进同一个网格，高亮层在下只做显示，textarea 在上接收输入，文字透明只留光标。
//! 上色、行号、滚动跟随与 Tab 缩进由 runtime 的 `kxedCodeEditor` 组件完成，它只写 `<code>` 的 textContent。

use super::syntax::CodeSyntax;
use super::CodeEditor;
use crate::sdui::schema::{field::FieldChrome, ClosureCtx, ElementKind};
use crate::sdui::{write_el, AttrBag, AttrBagExt, Lazy, PreparedField, RenderSink};

impl CodeEditor {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let (wrap_attrs, show_line_numbers, textarea_attrs) = {
            let ctx = prepared.ctx();
            let options = serde_json::json!({ "tab": self.indent.get(&ctx) });
            let wrap_attrs = AttrBag::new()
                .class(ElementKind::CODE_EDITOR_WRAP.default_classes())
                .attr("x-data", format!("kxedCodeEditor({options})"));
            let show_line_numbers = self.line_numbers.get(&ctx);
            let rows = self.rows.get(&ctx).max(1);
            let textarea_attrs = textarea_attributes(&prepared, rows);
            (wrap_attrs, show_line_numbers, textarea_attrs)
        };
        let syntax = self.syntax;
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                write_el(s, "div", &wrap_attrs, |s2| {
                    if show_line_numbers {
                        render_gutter(&value, s2);
                    }
                    render_highlight(syntax, &value, s2);
                    write_el(s2, "textarea", &textarea_attrs, |s3| {
                        s3.buf.push_raw("\n");
                        s3.buf.push_escaped(&value);
                    });
                });
            }),
            FieldChrome::Group,
            None,
            sink,
        );
    }
}

/// 行号是装饰而不是内容：真源是 textarea 的行数，输入时由 Alpine 重算，因此对辅助技术隐藏。
fn render_gutter(value: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new()
        .class(ElementKind::CODE_EDITOR_GUTTER.default_classes())
        .aria("hidden", "true")
        .attr("x-ref", "gutter");
    let numbers = line_numbers(value);
    write_el(sink, "div", &attrs, |s| s.buf.push_escaped(&numbers));
}

/// 与浏览器侧 `Array.from(...).join('\n')` 同一种拼法：行号之间只有换行，末尾不留空行，首屏与重绘后的行号列因此逐行对齐。
fn line_numbers(value: &str) -> String {
    (1..=value.split('\n').count())
        .map(|line| line.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 首屏高亮服务端给不了：Prism 是浏览器库，这里只能给转义后的纯文本。
/// 浏览器随后改的是 `<code>` 的 textContent，代码里的标记因此始终是文本节点。
/// Prism 给没有 tabindex 的 `<pre>` 补 `tabindex="0"`，显式写 -1 才能让这层镜像不进 Tab 序。
fn render_highlight(syntax: CodeSyntax, value: &str, sink: &mut RenderSink<'_>) {
    let pre_attrs = AttrBag::new()
        .class(ElementKind::CODE_EDITOR_HIGHLIGHT.default_classes())
        .aria("hidden", "true")
        .tabindex(-1)
        .attr("x-ref", "highlight");
    let code_attrs = AttrBag::new().class(syntax.class()).attr("x-ref", "code");
    write_el(sink, "pre", &pre_attrs, |s| {
        write_el(s, "code", &code_attrs, |s2| s2.buf.push_escaped(value));
    });
}

/// 值前面多写一个换行：HTML 解析器会丢掉 `<textarea>` 起始标签后紧跟的第一个换行，不补这一个，以换行开头的代码就会比高亮层少一行。`<pre>` 没有这条规则，不能照做。
fn textarea_attributes(prepared: &PreparedField<'_>, rows: u16) -> AttrBag {
    prepared
        .control_attributes()
        .id(&prepared.name)
        .name(&prepared.name)
        .attr("rows", rows.to_string())
        .attr("wrap", "off")
        .attr("spellcheck", "false")
        .attr("autocomplete", "off")
        .attr("autocapitalize", "off")
        .attr("autocorrect", "off")
        .attr("x-on:input", "paint()")
        .attr("x-on:scroll", "follow()")
        .attr("x-on:keydown.tab", "indent($event)")
        .attr("x-ref", "input")
}

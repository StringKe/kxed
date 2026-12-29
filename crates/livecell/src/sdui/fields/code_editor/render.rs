//! CodeEditor 的渲染。行号列、Prism 高亮层与 textarea 三者进同一个网格，高亮层在下只做显示，textarea 在上接收输入，文字透明只留光标。
//! 滚动与拖拽调高都在外壳上，三层一起移动，样式按外壳的 `--kxed-editor-rows` 换算初始高度。
//! 上色、行号、翻页与 Tab 缩进由 runtime 的 `kxedCodeEditor` 组件完成，它写代码时只写 `<code>` 的 textContent。

use super::CodeEditor;
use super::syntax::CodeSyntax;
use crate::sdui::schema::{ClosureCtx, ElementKind, field::FieldChrome, shape::Leaf};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreparedField, RenderSink, RenderSsr, view};

impl CodeEditor {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let prepared = prepared.shaped(Leaf::Editor);
        let (wrap_attrs, show_line_numbers, textarea_attrs, leave_hint) = {
            let ctx = prepared.ctx();
            let options = serde_json::json!({ "tab": self.indent.get(&ctx) });
            let rows = self.rows.get(&ctx).max(1);
            let mut wrap_attrs = AttrBag::new()
                .class(ElementKind::CODE_EDITOR_WRAP.default_classes())
                .attr("style", format!("--kxed-editor-rows:{rows}"))
                .attr("x-data", format!("kxedCodeEditor({options})"));
            // 有的浏览器把能滚动的元素也排进 Tab 序，外壳会在 textarea 前多占一站。禁用时 textarea 不接焦点，留着外壳这一站才能用键盘滚动。
            if !self.field.is_disabled(&ctx) {
                wrap_attrs = wrap_attrs.attr("tabindex", "-1");
            }
            let show_line_numbers = self.line_numbers.get(&ctx);
            let mut textarea_attrs = textarea_attributes(&prepared);
            // 只读与禁用时 Tab 不被拦截，不需要离开提示。
            let leave_hint = if self.field.is_interactive(&ctx) {
                let id = format!("{}-keys", prepared.name);
                let mut described = prepared.described_by(&ctx);
                described.push(id.clone());
                textarea_attrs = textarea_attrs.aria("describedby", described.join(" "));
                Some((id, ctx.sdui("sdui-code-editor-leave-hint")))
            } else {
                None
            };
            (wrap_attrs, show_line_numbers, textarea_attrs, leave_hint)
        };
        let syntax = self.syntax;
        let value_ref = value.as_str();
        let textarea_value = format!("\n{value}");
        let control = view! {
            <div ..wrap_attrs>
                @if show_line_numbers {
                    {Lazy::new(|s: &mut RenderSink<'_>| render_gutter(value_ref, s))}
                }
                {Lazy::new(|s: &mut RenderSink<'_>| render_highlight(syntax, value_ref, s))}
                <textarea ..textarea_attrs>{textarea_value.as_str()}</textarea>
            </div>
        };
        prepared.wrap_control(
            FieldChrome::Group,
            |s| {
                crate::sdui::bundles::push_sdui_components(s);
                control.render_to(s);
                if let Some((id, text)) = &leave_hint {
                    view! { <p id={id.as_str()} class="kxed-code-editor-hint">{text.as_str()}</p> }
                        .render_to(s);
                }
            },
            sink,
        );
    }
}

/// 行号是装饰而不是内容：真源是 textarea 的行数，输入时由 Alpine 重算，因此对辅助技术隐藏。
fn render_gutter(value: &str, sink: &mut RenderSink<'_>) {
    let class = ElementKind::CODE_EDITOR_GUTTER.default_classes();
    let numbers = line_numbers(value);
    sink.render(view! {
        <div class=class aria-hidden="true" x-ref="gutter">{numbers.as_str()}</div>
    });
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
    let pre_class = ElementKind::CODE_EDITOR_HIGHLIGHT.default_classes();
    let code_class = syntax.class();
    sink.render(view! {
        <pre class=pre_class aria-hidden="true" tabindex="-1">
            <code class=code_class x-ref="code">{value}</code>
        </pre>
    });
}

/// 值前面多写一个换行：HTML 解析器会丢掉 `<textarea>` 起始标签后紧跟的第一个换行，不补这一个，以换行开头的代码就会比高亮层少一行。`<pre>` 没有这条规则，不能照做。
fn textarea_attributes(prepared: &PreparedField<'_>) -> AttrBag {
    prepared
        .control_attributes()
        .id(&prepared.name)
        .name(&prepared.name)
        .attr("wrap", "off")
        .attr("spellcheck", "false")
        .attr("autocomplete", "off")
        .attr("autocapitalize", "off")
        .attr("autocorrect", "off")
        .attr("x-on:input", "paint()")
        .attr("x-on:keydown.tab", "indent($event)")
        .attr("x-ref", "input")
}

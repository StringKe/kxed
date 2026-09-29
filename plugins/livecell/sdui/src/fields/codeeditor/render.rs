//! CodeEditor 的渲染。行号列、Prism 高亮层与 textarea 三者进同一个网格，
//! 高亮层在下只做显示，textarea 在上接收输入，文字透明只留光标。

use super::language::CodeLanguage;
use super::{runtime, CodeEditor};
use crate::schema::{field::FieldChrome, ClosureCtx, ElementKind};
use crate::{Html, HtmlCode, HtmlDiv, HtmlPre, HtmlTextarea, PreparedField, ToHtml};

impl CodeEditor {
    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, value) = self.field.bind(&self.value, context);
        let ctx = prepared.ctx();
        let mut wrap = HtmlDiv::new()
            .class(ElementKind::CODE_EDITOR_WRAP.default_classes())
            .attr("x-data", runtime::editor_data(&self.indent.get(&ctx)))
            .attr("x-init", runtime::INIT);
        if self.line_numbers.get(&ctx) {
            wrap = wrap.child(gutter(&value));
        }
        let control = wrap
            .child(highlight(self.language, &value))
            .child(textarea(&prepared, &value, self.rows.get(&ctx).max(1)))
            .to_html();
        // 重绘脚本挂在渲染结果上而不是字段资源上：这样它一定排在 Prism core 与
        // language component 之后，首屏那次重绘执行时 grammar 已经就位。
        prepared
            .wrap(control, FieldChrome::Group, None)
            .script(runtime::repaint_script())
    }
}

/// 行号是装饰而不是内容：真源是 textarea 的行数，输入时由 Alpine 重算，因此对辅助技术隐藏。
fn gutter(value: &str) -> Html {
    HtmlDiv::new()
        .class(ElementKind::CODE_EDITOR_GUTTER.default_classes())
        .aria("hidden", "true")
        .attr("x-ref", "gutter")
        .child(Html::text(&line_numbers(value)))
        .to_html()
}

/// 与浏览器侧 `Array.from(...).join('\n')` 同一种拼法：行号之间只有换行，末尾不留空行，
/// 首屏与重绘后的行号列因此逐行对齐。
fn line_numbers(value: &str) -> String {
    (1..=value.split('\n').count())
        .map(|line| line.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 首屏高亮服务端给不了：Prism 是浏览器库，这里只能给转义后的纯文本。
/// 浏览器随后改的是 `<code>` 的 textContent，代码里的标记因此始终是文本节点。
/// Prism 给没有 tabindex 的 `<pre>` 补 `tabindex="0"`，显式写 -1 才能让这层镜像不进 Tab 序。
fn highlight(language: CodeLanguage, value: &str) -> Html {
    HtmlPre::new()
        .class(ElementKind::CODE_EDITOR_HIGHLIGHT.default_classes())
        .aria("hidden", "true")
        .tabindex(-1)
        .attr("x-ref", "highlight")
        .child(
            HtmlCode::new()
                .class(language.class())
                .attr("x-ref", "code")
                .child(Html::text(value)),
        )
        .to_html()
}

/// 值前面多写一个换行：HTML 解析器会丢掉 `<textarea>` 起始标签后紧跟的第一个换行，
/// 不补这一个，以换行开头的代码就会比高亮层少一行。`<pre>` 没有这条规则，不能照做。
fn textarea(prepared: &PreparedField<'_>, value: &str, rows: u16) -> Html {
    HtmlTextarea::new()
        .with_attributes(prepared.control_attributes())
        .id(&prepared.name)
        .name(&prepared.name)
        .rows(rows)
        .wrap("off")
        .spellcheck(false)
        .autocomplete("off")
        .attr("autocapitalize", "off")
        .attr("autocorrect", "off")
        .attr("x-ref", "input")
        .attr("x-on:input", runtime::PAINT)
        .attr("x-on:scroll", runtime::FOLLOW)
        .attr("x-on:keydown.tab", runtime::INDENT)
        .child(Html::trusted("\n"))
        .child(Html::text(value))
        .to_html()
}

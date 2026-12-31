//! 单元格内容装饰：截断、前后缀、图标、排版与复制按钮。装饰挂在 `Column` 上，因此每种列都白拿同一套语义，而不是各自再实现一遍。

use super::chrome::Column;
use super::prepared::PreparedColumn;
use crate::sdui::actions::CopyButton;
use crate::sdui::infolist::text_size_style;
use crate::sdui::overlay::hashed_key;
use crate::sdui::schema::{ClosureCtx, ElementKind, IconPosition, SchemaComponent};
use crate::sdui::value::{cell_text, truncate};
use crate::sdui::{Lazy, RenderSink, RenderSsr, Size, Style, Tooltip};

/// 列装饰与展示型列的样式。第三方 crate 展开 `column_builders!` 时也要拿到这份 CSS，因此它是函数而不是宏：`style!` 的 include 基准是调用宏的 crate，宏展开在别处会找不到文件。
pub fn column_style() -> Style {
    crate::sdui::style!(file: "assets/table-column.css")
}

impl Column {
    /// 展示文本的截断与前后缀。空串不参与装饰：空值该显示 placeholder，而不是被前后缀撑成一个看起来有内容的单元格。
    pub fn decorate_text(&self, text: &str, ctx: &ClosureCtx<'_>) -> String {
        if text.is_empty() {
            return self.placeholder.get(ctx);
        }
        let mut text = self.truncate_text(text);
        if let Some(prefix) = &self.prefix {
            text.insert_str(0, &prefix.get(ctx));
        }
        if let Some(suffix) = &self.suffix {
            text.push_str(&suffix.get(ctx));
        }
        text
    }

    /// 先按词数再按 char 数截断，两个上限可以同时声明。
    pub fn truncate_text(&self, text: &str) -> String {
        let text = match self.words {
            Some(words) => truncate_words(text, words),
            None => text.to_string(),
        };
        match self.limit {
            Some(limit) => truncate(&text, limit),
            None => text,
        }
    }

    /// 单元格的悬停说明：显式 tooltip 优先，其次是被截断列的记录原文，因此鼠标悬停仍能读到完整取值。原文不含前后缀，它们是展示装饰而不是数据。按列宽截断时服务端不知道是否放得下，一律给原文。
    pub(crate) fn cell_title(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        if let Some(tooltip) = &self.tooltip {
            return Some(tooltip.get(ctx));
        }
        if self.truncate {
            return Some(cell_text(ctx.get(&self.name)));
        }
        if self.limit.is_none() && self.words.is_none() {
            return None;
        }
        let full = cell_text(ctx.get(&self.name));
        (self.truncate_text(&full) != full).then_some(full)
    }

    /// 无截断与前后缀时可直接借用记录字符串，避免每格分配临时 `String`。
    pub(crate) const fn is_plain_text(&self) -> bool {
        self.words.is_none()
            && self.limit.is_none()
            && self.prefix.is_none()
            && self.suffix.is_none()
    }

    /// 与行无关的静态字号、字重声明，供表级 `Frame` 一次性预计算。
    pub(crate) fn static_text_style(&self) -> Vec<&'static str> {
        [
            text_size_style(self.text_size),
            self.weight.style(),
            self.monospace
                .then_some("font-family:var(--kxed-font-mono)"),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// 字号、字重与语义色的 inline 声明。取值来自 `Color` 常量，不经用户输入，因此拼进 style 属性不需要再过白名单。
    pub(crate) fn text_style(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        let color = self
            .color
            .as_ref()
            .map(|color| format!("color:{}", color.get(ctx).text_var()));
        self.static_text_style()
            .into_iter()
            .map(str::to_string)
            .chain(color)
            .collect()
    }
}

impl PreparedColumn<'_> {
    /// 展示文本：空值走 placeholder，非空按词数与 char 数截断后补前后缀。
    pub fn display_text(&self) -> String {
        self.decorated_text(&self.state())
    }

    /// 对已经格式化过的文本套同一套装饰，`format_state_using` 这类自定义文本用它。
    pub fn decorated_text(&self, text: &str) -> String {
        self.column().decorate_text(text, self.ctx())
    }

    /// 纯借用文本的零分配装饰出口：当列无链接、无整行链接、无图标且不可复制时直写转义文本。
    pub(crate) fn decorated_str(&self, text: &str, sink: &mut RenderSink<'_>) {
        let column = self.column();
        if column.url.is_none()
            && !self.has_filter_url()
            && column.cell_action.is_none()
            && !self.has_active_record_link()
            && column.icon.is_none()
            && !column.truncate
            && !column.copyable.get(self.ctx())
        {
            sink.buf.push_escaped(text);
            return;
        }
        self.decorated(text, sink);
    }

    /// 单元格内容的统一出口：先贴图标，再按列 URL 或整行行为包链接，最后挂复制按钮。
    /// 复制按钮留在链接外面，`<a>` 里嵌 `<button>` 不是合法的 HTML。
    pub fn decorated(&self, body: impl RenderSsr, sink: &mut RenderSink<'_>) {
        // 按列宽截断时取值单独成元素，省略号才不会落到复制按钮上。
        let truncate = self.column().truncate;
        // 外层改成 rtl 让省略号落在开头，`bdi` 把内容隔离成 ltr，冒号与数字不会换序。
        let start = truncate && self.column().truncate_start;
        if truncate {
            sink.buf.push_static(if start {
                "<span class=\"kxed-table-truncate-text\" data-kxed-truncate-start><bdi dir=\"ltr\">"
            } else {
                "<span class=\"kxed-table-truncate-text\">"
            });
        }
        self.linked(
            Lazy(|sink: &mut RenderSink<'_>| self.attach_icon(&body, sink)),
            sink,
        );
        if truncate {
            sink.buf
                .push_static(if start { "</bdi></span>" } else { "</span>" });
        }
        self.write_copy_button(sink);
    }

    /// 把列的 `cell_title` 写成单元格内容的 SDUI Tooltip：单根元素（如徽章/链接）直接挂 `data-kxed-tooltip-text` 零额外 DOM 节点，纯文本或多兄弟片段由 `Tooltip` 自动包一层 span。
    pub fn wrap_cell_tooltip(&self, body: impl RenderSsr, sink: &mut RenderSink<'_>) {
        let column = self.column();
        let title = column
            .cell_title(self.ctx())
            .filter(|text| !text.is_empty());
        if !column.truncate && title.is_none() {
            body.render_to(sink);
            return;
        }
        let mut raw_html = sink.capture(|inner| inner.render(body));
        if column.truncate {
            // 空内容不套壳，窄屏卡片据此整个省掉空字段。
            if raw_html.is_empty() {
                return;
            }
            raw_html = format!("<span class=\"kxed-table-truncate\">{raw_html}</span>");
        }
        // 露末尾的列要能用键盘看全文；单元格本身已有链接或按钮时焦点落在它们上。
        let focusable = column.truncate_start
            && column.url.is_none()
            && column.cell_action.is_none()
            && !self.has_filter_url()
            && !self.has_active_record_link();
        match title {
            Some(text) => {
                let mut tooltip = Tooltip::raw_html(text, raw_html)
                    .key(format!("cell-{}", hashed_key(&self.field_path())));
                if focusable {
                    tooltip = tooltip.focusable();
                }
                tooltip.render_schema(self.ctx(), sink)
            }
            None => sink.buf.push_raw(&raw_html),
        }
    }

    /// 图标是装饰而不是内容：它带 aria-hidden，屏幕阅读器读到的仍然是取值本身。
    fn attach_icon(&self, body: &impl RenderSsr, sink: &mut RenderSink<'_>) {
        let Some(icon) = &self.column().icon else {
            body.render_to(sink);
            return;
        };
        let write_icon = |sink: &mut RenderSink<'_>| {
            let class = ElementKind::TABLE_CELL_ICON.default_classes();
            let icon_html = icon.get(self.ctx());
            sink.render(crate::view! {
                <span class={class} aria-hidden="true">{&icon_html}</span>
            });
        };
        match self.column().icon_position {
            IconPosition::Before => {
                write_icon(sink);
                body.render_to(sink);
            }
            IconPosition::After => {
                body.render_to(sink);
                write_icon(sink);
            }
        }
    }

    /// 复制按钮是纯客户端行为：它自带 `x-data` 作用域，因此不依赖祖先上是否已有 Alpine 组件，也不回传服务端。复制的是记录原文，不是截断与加缀之后的展示文本。
    fn write_copy_button(&self, sink: &mut RenderSink<'_>) {
        if !self.column().copyable.get(self.ctx()) {
            return;
        }
        let text = self.state();
        if text.is_empty() {
            return;
        }
        let copy_label = self.column().copy_label.get(self.ctx());
        let target = self.column().header_label(self.ctx());
        let aria_label = CopyButton::named(self.ctx(), &copy_label, &target);
        CopyButton::make(text.as_str())
            .label(copy_label.as_str())
            .aria_label(aria_label)
            .size(Size::Sm)
            .render_with_context(self.ctx(), sink);
    }
}

/// 按空白分词截断并补省略号，切点取原文的 char 边界，因此多字节字符不会被切成半个码位。
fn truncate_words(text: &str, words: usize) -> String {
    let mut counted = 0usize;
    let mut inside = false;
    for (index, character) in text.char_indices() {
        if character.is_whitespace() {
            inside = false;
            continue;
        }
        if inside {
            continue;
        }
        inside = true;
        counted += 1;
        if counted > words {
            return format!("{}...", text[..index].trim_end());
        }
    }
    text.to_string()
}

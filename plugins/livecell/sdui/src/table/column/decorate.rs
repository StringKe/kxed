//! 单元格内容装饰：截断、前后缀、图标、排版与复制按钮。装饰挂在 `Column` 上，
//! 因此每种列都白拿同一套语义，而不是各自再实现一遍。

use super::chrome::Column;
use super::prepared::PreparedColumn;
use crate::infolist::text_size_style;
use crate::overlay::hashed_key;
use crate::schema::{ClosureCtx, ElementKind, IconPosition, SchemaComponent};
use crate::value::{cell_text, truncate};
use crate::{Html, HtmlButton, HtmlSpan, Style, ToHtml, Tooltip};

/// 列装饰与展示型列的样式。第三方 crate 展开 `column_builders!` 时也要拿到这份 CSS，
/// 因此它是函数而不是宏：`style!` 的 include 基准是调用宏的 crate，宏展开在别处会找不到文件。
pub fn column_style() -> Style {
    crate::style!(file: "assets/table-column.css")
}

impl Column {
    /// 展示文本的截断与前后缀。空串不参与装饰：空值该显示 placeholder，
    /// 而不是被前后缀撑成一个看起来有内容的单元格。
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

    /// 单元格的悬停说明：显式 tooltip 优先，其次是被截断列的记录原文，
    /// 因此鼠标悬停仍能读到完整取值。原文不含前后缀，它们是展示装饰而不是数据。
    pub(crate) fn cell_title(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        if let Some(tooltip) = &self.tooltip {
            return Some(tooltip.get(ctx));
        }
        if self.limit.is_none() && self.words.is_none() {
            return None;
        }
        let full = cell_text(ctx.get(&self.name));
        (self.truncate_text(&full) != full).then_some(full)
    }

    /// 字号、字重与语义色的 inline 声明。取值来自 `Color` 常量，不经用户输入，
    /// 因此拼进 style 属性不需要再过白名单。
    pub(crate) fn text_style(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        let color = self
            .color
            .as_ref()
            .map(|color| format!("color:{}", color.get(ctx).text_var()));
        [text_size_style(self.text_size), self.weight.style()]
            .into_iter()
            .flatten()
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

    /// 单元格内容的统一出口：先贴图标，再按列 URL 或整行行为包链接，最后挂复制按钮。
    /// 复制按钮留在链接外面，`<a>` 里嵌 `<button>` 不是合法的 HTML。
    pub fn decorated(&self, body: Html) -> Html {
        let content = self.linked(self.attach_icon(body));
        match self.copy_button() {
            Some(button) => Html::fragment([content, button]),
            None => content,
        }
    }

    /// 把列的 `cell_title` 写成包在单元格内容外的 SDUI Tooltip，内容先包一层 span，说明关联到整段内容。
    /// 每行每列一个 tooltip，id 由本行本列的编辑路径导出：同一段说明在多行里不会输出重复 id。
    pub fn wrap_cell_tooltip(&self, body: Html) -> Html {
        let column = self.column();
        match column
            .cell_title(self.ctx())
            .filter(|text| !text.is_empty())
        {
            Some(text) => Tooltip::html(text, HtmlSpan::new().child(body).to_html())
                .key(format!("cell-{}", hashed_key(&self.field_path())))
                .render_schema(self.ctx()),
            None => body,
        }
    }

    /// 图标是装饰而不是内容：它带 aria-hidden，屏幕阅读器读到的仍然是取值本身。
    fn attach_icon(&self, body: Html) -> Html {
        let Some(icon) = &self.column().icon else {
            return body;
        };
        let icon = HtmlSpan::new()
            .class(ElementKind::TABLE_CELL_ICON.default_classes())
            .aria("hidden", "true")
            .child(icon.get(self.ctx()))
            .to_html();
        match self.column().icon_position {
            IconPosition::Before => Html::fragment([icon, body]),
            IconPosition::After => Html::fragment([body, icon]),
        }
    }

    /// 复制按钮是纯客户端行为：它自带 `x-data` 作用域，因此不依赖祖先上是否已有 Alpine 组件，
    /// 也不回传服务端。复制的是记录原文，不是截断与加缀之后的展示文本。
    fn copy_button(&self) -> Option<Html> {
        if !self.column().copyable.get(self.ctx()) {
            return None;
        }
        let text = self.state();
        if text.is_empty() {
            return None;
        }
        Some(
            HtmlButton::new()
                .r#type("button")
                .class(ElementKind::COPY_BUTTON.default_classes())
                .data("livecell-copy", text)
                .child(Html::text(&self.column().copy_label.get(self.ctx())))
                .to_html(),
        )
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

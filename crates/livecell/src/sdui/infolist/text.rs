//! 文本 entry：只读详情里最常用的一种，可截断、可挂前后缀，也可显式按清洗后的 HTML 输出。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};
use crate::sdui::value::{standard_date_time, truncate};
use crate::sdui::{sanitize_html, Html, HtmlTime, ToHtml};

/// 文本条目。默认按 `cell_text` 规则文本化取值，`format_state_using` 覆盖这条规则；除非显式调用 `html`，结果一律经 `Html::text` 转义。
pub struct TextEntry {
    entry: Entry,
    text: Option<Closure<String>>,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
    limit: Option<usize>,
    html: bool,
    markdown: bool,
    viewer_time_zone: bool,
}

impl TextEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            text: None,
            prefix: None,
            suffix: None,
            limit: None,
            html: false,
            markdown: false,
            viewer_time_zone: false,
        }
    }

    /// 自定义文本化。闭包上下文以整条记录为求值根，日期与金额这类本地化格式化由产品在这里完成，schema 层不带任何区域设置。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    pub fn prefix(mut self, prefix: impl IntoClosure<String>) -> Self {
        self.prefix = Some(prefix.into_closure());
        self
    }

    pub fn suffix(mut self, suffix: impl IntoClosure<String>) -> Self {
        self.suffix = Some(suffix.into_closure());
        self
    }

    /// 超过指定字符数后截断并补省略号。截断作用在取值文本上，前后缀不计入。
    pub fn limit(mut self, characters: usize) -> Self {
        self.limit = Some(characters);
        self
    }

    /// 取值是 ISO 8601 时刻时按查看者的时区显示，与 `DateColumn::viewer_time_zone` 同一机制：服务端写 `YYYY-MM-DD HH:mm:ss UTC`，browser runtime 把带 `Z` 或时差的 `datetime` 换算成本地时间。`format_state_using` 给出的文本不换算，截断对时刻不生效。
    pub fn viewer_time_zone(mut self) -> Self {
        self.viewer_time_zone = true;
        self
    }

    /// 把取值当作 HTML 输出：先经 `sanitize_html` 按 `RichText` 白名单清洗，再不转义地进入页面；截断与前后缀会切坏标签，因此对它不生效。
    pub fn html(mut self) -> Self {
        self.html = true;
        self
    }

    /// 把取值当作 Markdown 渲染，与 `MarkdownEditor` 预览同一套排版；`MarkdownEditor` 存下的字段在详情里用它展示，截断与前后缀对它不生效。
    pub fn markdown(mut self) -> Self {
        self.markdown = true;
        self
    }
}

impl InfolistEntry for TextEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let mut text = match &self.text {
            Some(text) => text.get(prepared.ctx()),
            None => prepared.state(),
        };
        if text.is_empty() {
            return prepared.placeholder();
        }
        if self.html {
            return Html::dangerously_from_raw(sanitize_html(&text));
        }
        if self.markdown {
            return crate::sdui::markdown_body(&text);
        }
        if self.viewer_time_zone && self.text.is_none() {
            // runtime 改写整个 `<time>` 的文字，前后缀因此放在它外面。
            let time = HtmlTime::new()
                .datetime(&text)
                .data("livecell-local-time", "datetime")
                .child(Html::text(&standard_date_time(&text)))
                .to_html();
            let affix = |slot: &Option<Closure<String>>| {
                slot.as_ref()
                    .map(|text| Html::text(&text.get(prepared.ctx())))
            };
            let parts = affix(&self.prefix)
                .into_iter()
                .chain([time])
                .chain(affix(&self.suffix));
            return Html::fragment(parts);
        }
        if let Some(limit) = self.limit {
            text = truncate(&text, limit);
        }
        if let Some(prefix) = &self.prefix {
            text.insert_str(0, &prefix.get(prepared.ctx()));
        }
        if let Some(suffix) = &self.suffix {
            text.push_str(&suffix.get(prepared.ctx()));
        }
        Html::text(&text)
    }
}

entry_builders!(TextEntry);

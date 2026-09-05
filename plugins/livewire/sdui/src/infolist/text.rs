//! 文本 entry：只读详情里最常用的一种，可截断、可挂前后缀，也可显式交出 raw HTML 出口。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::schema::{Closure, ElementKind, IntoClosure};
use crate::value::truncate;
use crate::Html;

/// 文本条目。默认按 `cell_text` 规则文本化取值，`format_state_using` 覆盖这条规则；
/// 除非显式调用 `trusted_html`，结果一律经 `Html::text` 转义。
pub struct TextEntry {
    entry: Entry,
    text: Option<Closure<String>>,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
    limit: Option<usize>,
    trusted: bool,
}

impl TextEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            text: None,
            prefix: None,
            suffix: None,
            limit: None,
            trusted: false,
        }
    }

    /// 自定义文本化。闭包上下文以整条记录为求值根，日期与金额这类本地化格式化
    /// 由产品在这里完成，schema 层不带任何区域设置。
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

    /// 把取值当作已经可信的 HTML 直接输出，不经 `Html::text` 转义。调用方必须自己清洗内容：
    /// 记录里的一段 `<script>` 会原样进入页面。截断与前后缀会切坏标签，因此对它不生效。
    pub fn trusted_html(mut self) -> Self {
        self.trusted = true;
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
        if self.trusted {
            return Html::trusted(text);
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

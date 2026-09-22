//! 代码 entry：取值原样排进 `<pre><code>`。内容仍经 `Html::text` 转义，
//! 代码块只改排版，不改变取值是否可信这件事。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::schema::{Closure, ElementKind, IntoClosure};
use crate::{Html, HtmlCode, HtmlPre, ToHtml};

/// 代码条目：日志、SQL、配置片段这类需要保留空白与换行的取值用它。
pub struct CodeEntry {
    entry: Entry,
    language: Option<Closure<String>>,
}

impl CodeEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE),
            language: None,
        }
    }

    /// 语言标记写成 `data-language`，供主题或高亮器识别；schema 层不自带高亮。
    pub fn language(mut self, language: impl IntoClosure<String>) -> Self {
        self.language = Some(language.into_closure());
        self
    }
}

impl InfolistEntry for CodeEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let text = prepared.state();
        if text.is_empty() {
            return prepared.placeholder();
        }
        let mut block = HtmlPre::new().class(ElementKind::INFOLIST_CODE.default_classes());
        if let Some(language) = &self.language {
            let language = language.get(prepared.ctx());
            if !language.is_empty() {
                block = block.data("language", language);
            }
        }
        block
            .child(HtmlCode::new().child(Html::text(&text)))
            .to_html()
    }
}

entry_builders!(CodeEntry);

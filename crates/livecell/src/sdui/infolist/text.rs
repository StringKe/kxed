//! 文本 entry：只读详情里最常用的一种，可截断、可挂前后缀，也可显式按清洗后的 HTML、Markdown 或富文本文档输出。

use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use super::InfolistEntry;
use crate::sdui::display::{display_style, state_builders, StateDisplay};
use crate::sdui::schema::{Closure, Color, ElementKind, IntoClosure};
use crate::sdui::value::truncate;
use crate::sdui::{
    push_style, sanitize_html, RenderSink, RenderSsr, RichTextDoc, RichTextRules, TimeDisplay,
};
use serde_json::Value;
use std::collections::HashMap;

type Resolve = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// `rich_text` 展示需要的三样：解析规则，以及把图片 token 与链接目标换成地址的函数。
struct RichTextView {
    rules: RichTextRules,
    image_url: Resolve,
    target_url: Resolve,
}

/// 文本条目。默认按 `cell_text` 规则文本化取值，`format_state_using` 覆盖这条规则；除非显式调用 `html`，结果一律经 `Html::text` 转义。
pub struct TextEntry {
    entry: Entry,
    text: Option<Closure<String>>,
    prefix: Option<Closure<String>>,
    suffix: Option<Closure<String>>,
    limit: Option<usize>,
    html: bool,
    markdown: bool,
    rich_text: Option<RichTextView>,
    viewer_time_zone: bool,
    raw_bool: bool,
    states: HashMap<String, StateDisplay>,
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
            rich_text: None,
            viewer_time_zone: false,
            raw_bool: false,
            states: HashMap::new(),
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

    /// 把取值当作 HTML 输出：先经 `sanitize_html` 按白名单清洗，再不转义地进入页面；截断与前后缀会切坏标签，因此对它不生效。
    pub fn html(mut self) -> Self {
        self.html = true;
        self
    }

    /// 把取值当作富文本文档渲染进 `.kxed-rich-text-body`，`RichText` 存下的字段在详情里用它展示；截断与前后缀对它不生效。
    /// `rules` 传与字段相同的规则（没自定义协议就是 `RichTextRules::all()`），两个函数把图片 token 与链接目标换成地址。
    /// 文档为空白或解析失败时显示空值占位。
    pub fn rich_text(
        mut self,
        rules: RichTextRules,
        image_url: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
        target_url: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.rich_text = Some(RichTextView {
            rules,
            image_url: Box::new(image_url),
            target_url: Box::new(target_url),
        });
        self
    }

    /// 把取值当作 Markdown 渲染，与 `MarkdownEditor` 预览同一套排版；`MarkdownEditor` 存下的字段在详情里用它展示，截断与前后缀对它不生效。
    pub fn markdown(mut self) -> Self {
        self.markdown = true;
        self
    }

    /// 取值用等宽字体（`--kxed-font-mono`），适合 ID、哈希与标识；与 `TextColumn::monospace` 同一字体 token。
    pub fn monospace(mut self) -> Self {
        self.entry
            .extra_classes
            .push(Closure::value("kxed-infolist-entry-mono".to_owned()));
        self
    }

    /// 遇到 JSON 布尔值时关闭默认语义徽章，保留原始字面量 `true`/`false`。
    pub fn raw_bool(mut self) -> Self {
        self.raw_bool = true;
        self
    }

    state_builders!();
}

impl InfolistEntry for TextEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        if let Some(view) = &self.rich_text {
            let doc = prepared
                .resolved()
                .and_then(|value| RichTextDoc::parse(&value, &view.rules).ok())
                .filter(|doc| !doc.is_blank());
            let Some(doc) = doc else {
                prepared.placeholder(sink);
                return;
            };
            let html = doc.to_html(&*view.image_url, &*view.target_url);
            push_style(sink, crate::sdui::style!(file: "assets/richtext-body.css"));
            sink.render(crate::view! {
                <div class="kxed-rich-text-body">{crate::PreEscaped(&html)}</div>
            });
            return;
        }
        if self.text.is_none()
            && !self.raw_bool
            && !self.html
            && !self.markdown
            && !self.viewer_time_zone
        {
            if let Some(Value::Bool(flag)) = prepared.resolved().as_deref() {
                let raw = if *flag { "true" } else { "false" };
                let display = self.states.get(raw);
                let label = display
                    .and_then(|item| item.label.as_ref())
                    .map(|label| label.get(prepared.ctx()))
                    .unwrap_or_else(|| {
                        let key = if *flag { "sdui-yes" } else { "sdui-no" };
                        crate::sdui::i18n::msg(key).get(prepared.ctx())
                    });
                let color = display.and_then(|item| item.color).unwrap_or(if *flag {
                    Color::Success
                } else {
                    Color::Gray
                });
                let class = format!("kxed-badge {}", color.class());
                sink.render(crate::view! {
                    <span class={&class} data-variant="light">{&label}</span>
                });
                push_style(sink, display_style());
                return;
            }
        }
        let raw_state = prepared.state();
        let display = self.states.get(&raw_state);
        let mut text = match &self.text {
            Some(text) => text.get(prepared.ctx()),
            None => {
                if raw_state.is_empty() {
                    prepared.placeholder(sink);
                    return;
                }
                display
                    .and_then(|item| item.label.as_ref())
                    .map(|label| label.get(prepared.ctx()))
                    .unwrap_or(raw_state)
            }
        };
        if text.is_empty() {
            prepared.placeholder(sink);
            return;
        }
        if self.html {
            sink.buf.push_raw(&sanitize_html(&text));
            return;
        }
        if self.markdown {
            crate::sdui::markdown_body(&text).render_to(sink);
            return;
        }
        if self.viewer_time_zone && self.text.is_none() {
            // runtime 改写整个 `<time>` 的文字，前后缀因此放在它外面。
            if let Some(prefix) = &self.prefix {
                sink.buf.push_escaped(&prefix.get(prepared.ctx()));
            }
            TimeDisplay::iso(text).render_to(sink);
            if let Some(suffix) = &self.suffix {
                sink.buf.push_escaped(&suffix.get(prepared.ctx()));
            }
            return;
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
        if let Some(color) = display.and_then(|item| item.color) {
            let class = format!("kxed-badge {}", color.class());
            sink.render(crate::view! {
                <span class={&class} data-variant="light">{&text}</span>
            });
            push_style(sink, display_style());
            return;
        }
        sink.buf.push_escaped(&text);
    }
}

entry_builders!(TextEntry);

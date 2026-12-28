//! 文本 entry：只读详情里最常用的一种，可截断、可挂前后缀，也可显式按清洗后的 HTML、Markdown 或富文本正文输出。

use super::InfolistEntry;
use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use crate::sdui::display::{StateDisplay, display_style, state_builders};
use crate::sdui::schema::{Closure, Color, ElementKind, IntoClosure};
use crate::sdui::value::truncate;
use crate::sdui::{RenderSink, RenderSsr, TimeDisplay, push_style, sanitize_html};
use serde_json::Value;
use std::collections::HashMap;

struct RichTextView {
    content_css: Closure<String>,
    image_url: Closure<String>,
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
    content_language: Option<Closure<String>>,
    content_direction: Option<Closure<String>>,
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
            content_language: None,
            content_direction: None,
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

    /// 把取值当作 `RichText` 存下的 HTML 原样展示。正文放在 Shadow DOM 里，它的样式与页面互不影响；截断与前后缀对它不生效。
    /// 两个参数与字段的 `content_css`、`image_url` 相同：正文样式文本，以及把 `media:<token>` 换成地址的模板。
    pub fn rich_text(
        mut self,
        content_css: impl IntoClosure<String>,
        image_url: impl IntoClosure<String>,
    ) -> Self {
        self.rich_text = Some(RichTextView {
            content_css: content_css.into_closure(),
            image_url: image_url.into_closure(),
        });
        self
    }

    /// `rich_text` 正文的语言（BCP 47 标签，如 `ur`），写到正文宿主元素的 `lang` 上；不设时不写。
    pub fn content_language(mut self, language: impl IntoClosure<String>) -> Self {
        self.content_language = Some(language.into_closure());
        self
    }

    /// `rich_text` 正文的书写方向（`ltr`、`rtl` 或 `auto`），写到正文宿主元素的 `dir` 上；不设时不写。
    pub fn content_direction(mut self, direction: impl IntoClosure<String>) -> Self {
        self.content_direction = Some(direction.into_closure());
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
            let ctx = prepared.ctx();
            let source = match &self.text {
                Some(text) => text.get(ctx),
                None => prepared.state(),
            };
            let html = crate::sdui::rich_text::media_urls(&source, &view.image_url.get(ctx));
            let css = view.content_css.get(ctx);
            let lang = self.content_language.as_ref().map(|lang| lang.get(ctx));
            let dir = self.content_direction.as_ref().map(|dir| dir.get(ctx));
            crate::sdui::bundles::push_richtext(sink);
            push_style(sink, crate::sdui::style!(file: "assets/richtext-body.css"));
            // 外框留在宿主外面：正文里的 `:host` 规则改得到宿主，改不到它。
            sink.render(crate::view! {
                <div class="kxed-rich-html-frame">
                    <kxed-rich-html
                        lang={lang.as_deref()}
                        dir={dir.as_deref()}
                        data-css={&css}
                        data-html={&html}
                    ></kxed-rich-html>
                </div>
            });
            return;
        }
        if self.text.is_none()
            && !self.raw_bool
            && !self.html
            && !self.markdown
            && !self.viewer_time_zone
            && let Some(Value::Bool(flag)) = prepared.resolved().as_deref()
        {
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
            let body = crate::sdui::markdown_body(&text);
            if body.is_empty() {
                prepared.placeholder(sink);
            } else {
                body.render_to(sink);
            }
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

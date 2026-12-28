//! Markdown 源文本到 HTML 的转换。渲染全部发生在服务端，浏览器不加载任何 Markdown 库。打开 tables、strikethrough、task lists 与 footnotes 四个扩展，其余按 CommonMark 处理。

use crate::sdui::schema::ElementKind;
use crate::sdui::{RenderSink, RenderSsr, push_style};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};

/// 允许出现在链接与图片里的 URL scheme，判定前统一转小写。
const ALLOWED_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// 把 Markdown 源渲染成 HTML 片段。文本、代码块内容与代码块语言由 pulldown-cmark 的 HTML writer 转义，原始 HTML 与危险 URL 在进入 writer 之前就已经被 `SafeEvents` 丢掉，因此这里不需要再套一层 HTML 清洗库。
pub fn markdown_to_html(source: &str) -> String {
    let mut filter = SafeEvents::default();
    let events = Parser::new_ext(source, extensions())
        .filter(move |event| filter.keep(event))
        .map(namespaced_footnote)
        .flat_map(wrap_table_scroll);
    let mut output = String::new();
    html::push_html(&mut output, events);
    // SafeEvents 已丢弃原始 HTML，`<pre><code` 仅来自代码块事件，补 tabindex="0" 支持键盘横向滚动。
    output.replace("<pre><code", "<pre tabindex=\"0\"><code")
}

fn wrap_table_scroll<'a>(event: Event<'a>) -> impl Iterator<Item = Event<'a>> {
    let (before, after) = match &event {
        Event::Start(Tag::Table(_)) => (
            Some(Event::Html(
                "<div class=\"kxed-markdown-table-wrap\">".into(),
            )),
            None,
        ),
        Event::End(TagEnd::Table) => (None, Some(Event::Html("</div>".into()))),
        _ => (None, None),
    };
    before
        .into_iter()
        .chain(std::iter::once(event))
        .chain(after)
}

/// Markdown 只读展示视图：渲染进 `.kxed-markdown-body` 并自动上浮 `assets/markdown.css`。内容为空时不输出容器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownBody {
    html: String,
}

impl MarkdownBody {
    pub fn is_empty(&self) -> bool {
        self.html.is_empty()
    }
}

impl RenderSsr for MarkdownBody {
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        if self.html.is_empty() {
            return;
        }
        push_style(sink, crate::sdui::style!(file: "assets/markdown.css"));
        crate::view! {
            <div class={ElementKind::MARKDOWN_BODY.default_classes()}>
                {crate::PreEscaped(&self.html)}
            </div>
        }
        .render_to(sink);
    }
}

/// 只读展示入口：把 Markdown 渲染进 `.kxed-markdown-body`，与编辑器预览共用同一套排版和样式。渲染结果为空时不输出容器，外层的 `:empty` 规则照常生效。
pub fn markdown_body(source: &str) -> MarkdownBody {
    MarkdownBody {
        html: markdown_to_html(source),
    }
}

fn extensions() -> Options {
    // heading attributes 不开：那个扩展让源文本决定 id 与 class，等于把主题槽位交给用户输入。脚注同样会把标签写进 id 与 href，由 `namespaced_footnote` 改写。
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options
}

const FOOTNOTE_ID_PREFIX: &str = "kxed-fn-";

/// 脚注标签原样进 id 会让正文抢占页面上应用自己的 id（morph 目标、锚点）。改写成固定前缀加折叠后标签的 UTF-8 十六进制；折叠用 pulldown-cmark 匹配标签的同一套 unicase，它认作同一脚注的引用与定义得到同一 id。
fn namespaced_footnote(event: Event<'_>) -> Event<'_> {
    match event {
        Event::FootnoteReference(label) => Event::FootnoteReference(footnote_id(&label).into()),
        Event::Start(Tag::FootnoteDefinition(label)) => {
            Event::Start(Tag::FootnoteDefinition(footnote_id(&label).into()))
        }
        other => other,
    }
}

fn footnote_id(label: &str) -> String {
    let folded = unicase::UniCase::new(label).to_folded_case();
    format!(
        "{FOOTNOTE_ID_PREFIX}{}",
        kxed_utils::codec::encode_hex(folded.as_bytes())
    )
}

/// 有状态的事件过滤器。`TagEnd` 不携带 URL，结束事件是否放行只能查开始时的判定，因此 Link 与 Image 的判定按嵌套顺序入栈，`HtmlBlock` 内的全部事件按深度整段丢弃。
#[derive(Default)]
struct SafeEvents {
    html_block_depth: usize,
    link_verdicts: Vec<bool>,
}

impl SafeEvents {
    /// 原始 HTML 一律不透传：Markdown 源直接来自用户输入，`Html` 与 `InlineHtml` 放行任何一段都等于允许往页面里写 `<script>` 或事件属性。
    fn keep(&mut self, event: &Event<'_>) -> bool {
        match event {
            Event::Start(Tag::HtmlBlock) => {
                self.html_block_depth += 1;
                false
            }
            Event::End(TagEnd::HtmlBlock) => {
                self.html_block_depth = self.html_block_depth.saturating_sub(1);
                false
            }
            _ if self.html_block_depth > 0 => false,
            Event::Html(_) | Event::InlineHtml(_) => false,
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                let verdict = is_safe_url(dest_url);
                self.link_verdicts.push(verdict);
                verdict
            }
            // 丢掉的只是标签，内部文本仍按普通行内内容渲染，图片因此退化成 alt 文字而不是消失。
            Event::End(TagEnd::Link | TagEnd::Image) => self.link_verdicts.pop().unwrap_or(false),
            _ => true,
        }
    }
}

/// 只放行 http、https、mailto 与没有 scheme 的相对路径，其余一律拒绝，包括 `javascript:` 与 `data:`。认不出的 scheme 按拒绝处理，判定 fail-closed。
fn is_safe_url(url: &str) -> bool {
    // 浏览器解析 URL 前会先丢掉空白与控制字符，`java<TAB>script:` 这类写法照样能执行，因此判定 scheme 前先按同样的规则归一化。
    let normalized: String = url
        .chars()
        .filter(|character| !character.is_whitespace() && !character.is_control())
        .collect();
    let Some(colon) = normalized.find(':') else {
        return true;
    };
    // 冒号落在路径分隔符之后属于路径的一部分，例如 ./notes/a:b 与 #a:b，它们没有 scheme。
    if normalized[..colon].contains(['/', '?', '#']) {
        return true;
    }
    ALLOWED_SCHEMES.contains(&normalized[..colon].to_ascii_lowercase().as_str())
}

#[cfg(test)]
mod tests {
    use super::{footnote_id, is_safe_url, markdown_to_html};

    #[test]
    fn footnote_ids_carry_a_fixed_prefix_and_never_collide() {
        assert_eq!(footnote_id("feed"), "kxed-fn-66656564");
        assert_eq!(footnote_id("Feed"), footnote_id("feed"));
        assert_ne!(footnote_id("a.b"), footnote_id("a-b"));
        let html = markdown_to_html("x[^feed]\n\n[^feed]: y");
        assert!(
            !html.contains("\"feed\"") && !html.contains("\"#feed\""),
            "{html}"
        );
    }

    #[test]
    fn footnote_reference_and_definition_share_an_id_under_unicode_case_folding() {
        let html = markdown_to_html("x[^SS]\n\n[^ß]: y");
        let id = footnote_id("ß");
        assert_eq!(footnote_id("SS"), id);
        assert!(html.contains(&format!("href=\"#{id}\"")), "{html}");
        assert!(html.contains(&format!("id=\"{id}\"")), "{html}");
    }

    #[test]
    fn nested_link_and_image_verdicts_close_their_own_tags() {
        let unsafe_outer = markdown_to_html("[![logo](/a.png)](javascript:alert(1))");
        assert!(!unsafe_outer.contains("javascript:"), "{unsafe_outer}");
        assert!(!unsafe_outer.contains("<a "), "{unsafe_outer}");
        assert!(!unsafe_outer.contains("</a>"), "{unsafe_outer}");
        assert!(
            unsafe_outer.contains("<img src=\"/a.png\" alt=\"logo\" />"),
            "{unsafe_outer}"
        );

        let unsafe_inner = markdown_to_html("[![logo](data:image/svg+xml,x)](https://e.test)");
        assert!(!unsafe_inner.contains("data:"), "{unsafe_inner}");
        assert!(!unsafe_inner.contains("<img"), "{unsafe_inner}");
        assert!(
            unsafe_inner.contains("<a href=\"https://e.test\">logo</a>"),
            "{unsafe_inner}"
        );
    }

    #[test]
    fn scheme_check_ignores_whitespace_control_characters_and_case() {
        assert!(!is_safe_url("java\u{9}script:alert(1)"));
        assert!(!is_safe_url("JavaScript:alert(1)"));
        assert!(!is_safe_url("DATA:text/html,x"));
        assert!(!is_safe_url(":relative"));
        assert!(is_safe_url("./notes/a:b"));
        assert!(is_safe_url("#section"));
        assert!(is_safe_url("//cdn.example.com/x.png"));
    }

    #[test]
    fn code_blocks_are_keyboard_scrollable_and_tables_get_scroll_wrappers() {
        let html = markdown_to_html("```rs\nlet x = 1;\n```\n\n| A | B |\n| - | - |\n| 1 | 2 |");
        assert!(
            html.contains("<pre tabindex=\"0\"><code class=\"language-rs\">"),
            "{html}"
        );
        assert!(
            html.contains("<div class=\"kxed-markdown-table-wrap\"><table>"),
            "{html}"
        );
        assert!(html.contains("</table>\n</div>"), "{html}");
    }
}

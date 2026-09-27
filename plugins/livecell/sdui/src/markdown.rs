//! Markdown 源文本到 HTML 的转换。渲染全部发生在服务端，浏览器不加载任何 Markdown 库。
//! 打开 tables、strikethrough、task lists 与 footnotes 四个扩展，其余按 CommonMark 处理。

use crate::schema::ElementKind;
use crate::{Html, HtmlDiv, ToHtml};
use pulldown_cmark::{html, Event, Options, Parser, Tag, TagEnd};

/// 允许出现在链接与图片里的 URL scheme，判定前统一转小写。
const ALLOWED_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// 把 Markdown 源渲染成 HTML 片段。文本、代码块内容与代码块语言由 pulldown-cmark 的
/// HTML writer 转义，原始 HTML 与危险 URL 在进入 writer 之前就已经被 `SafeEvents` 丢掉，
/// 因此这里不需要再套一层 HTML 清洗库。
pub fn markdown_to_html(source: &str) -> String {
    let mut filter = SafeEvents::default();
    let events = Parser::new_ext(source, extensions()).filter(move |event| filter.keep(event));
    let mut output = String::new();
    html::push_html(&mut output, events);
    output
}

/// 只读展示入口：把 Markdown 渲染进 `.kxed-markdown-body`，与编辑器预览共用同一套排版和样式。
/// 渲染结果为空时返回空 `Html`，容器不进 DOM，外层的 `:empty` 规则照常生效。
pub fn markdown_body(source: &str) -> Html {
    let body = markdown_to_html(source);
    if body.is_empty() {
        return Html::default();
    }
    HtmlDiv::new()
        .class(ElementKind::MARKDOWN_BODY.default_classes())
        .child(Html::trusted(body))
        .to_html()
        .style(crate::style!(file: "assets/markdown.css"))
}

fn extensions() -> Options {
    // heading attributes 不开：那个扩展让源文本决定 id 与 class，等于把主题槽位交给用户输入。
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options
}

/// 有状态的事件过滤器。`TagEnd` 不再携带 URL，结束事件是否放行只能查开始时的判定，
/// 因此 Link 与 Image 的判定按嵌套顺序入栈，`HtmlBlock` 内的全部事件按深度整段丢弃。
#[derive(Default)]
struct SafeEvents {
    html_block_depth: usize,
    link_verdicts: Vec<bool>,
}

impl SafeEvents {
    /// 原始 HTML 一律不透传：Markdown 源直接来自用户输入，`Html` 与 `InlineHtml`
    /// 放行任何一段都等于允许往页面里写 `<script>` 或事件属性。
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

/// 只放行 http、https、mailto 与没有 scheme 的相对路径，其余一律拒绝，包括 `javascript:`
/// 与 `data:`。认不出的 scheme 按拒绝处理，判定 fail-closed。
fn is_safe_url(url: &str) -> bool {
    // 浏览器解析 URL 前会先丢掉空白与控制字符，`java<TAB>script:` 这类写法照样能执行，
    // 因此判定 scheme 之前先按同样的规则归一化。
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
    use super::{is_safe_url, markdown_body, markdown_to_html};

    #[test]
    fn drops_raw_html_blocks_and_keeps_markdown_structure() {
        let html = markdown_to_html("<script>alert(1)</script>\n\n**bold**");
        assert!(!html.contains("<script"));
        assert!(!html.contains("alert(1)"));
        assert!(html.contains("<strong>bold</strong>"));
    }

    #[test]
    fn drops_inline_html_without_dropping_surrounding_text() {
        let html = markdown_to_html("before <img src=x onerror=alert(1)> after");
        assert!(!html.contains("onerror"));
        assert!(html.contains("before"));
        assert!(html.contains("after"));
    }

    #[test]
    fn drops_links_and_images_that_carry_script_urls() {
        let html = markdown_to_html("[click](javascript:alert)\n\n![alt](data:text/html,x)");
        assert!(!html.contains("javascript:"));
        assert!(!html.contains("data:text/html"));
        assert!(!html.contains("<a "));
        assert!(!html.contains("</a>"));
        assert!(!html.contains("<img"));
        assert!(html.contains("click"));
        assert!(html.contains("alt"));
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
    fn keeps_allowed_schemes_and_relative_destinations() {
        let html = markdown_to_html("[a](https://example.com) [b](/docs/a.md) [c](mailto:x@y.z)");
        assert!(html.contains("href=\"https://example.com\""));
        assert!(html.contains("href=\"/docs/a.md\""));
        assert!(html.contains("href=\"mailto:x@y.z\""));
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
    fn escapes_code_block_content_and_language() {
        let html = markdown_to_html("```rust\nlet tag = \"<b>\";\n```");
        assert!(html.contains("class=\"language-rust\""));
        assert!(html.contains("&lt;b&gt;"));
        assert!(!html.contains("<b>"));
    }

    #[test]
    fn renders_the_enabled_extensions() {
        assert!(markdown_to_html("| a | b |\n| - | - |\n| 1 | 2 |").contains("<table>"));
        assert!(markdown_to_html("- [x] done").contains("type=\"checkbox\""));
        assert!(markdown_to_html("~~gone~~").contains("<del>"));
        assert!(markdown_to_html("text[^1]\n\n[^1]: note").contains("footnote-reference"));
    }

    #[test]
    fn body_container_stays_out_of_the_dom_for_blank_sources() {
        assert!(markdown_body("   ").as_str().is_empty());
        assert!(markdown_body("hi").as_str().contains("kxed-markdown-body"));
    }
}

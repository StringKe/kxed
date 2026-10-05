//! 浏览器提交或记录里存储的 HTML 片段在进入页面前的白名单清洗。

use ammonia::{Builder, UrlRelative};
use std::collections::HashSet;
use std::sync::LazyLock;

/// 标签集合取自 Trix 默认工具栏实际产出的元素；附件（figure、img）不在 `RichText` 合同内。
const TAGS: [&str; 12] = [
    "div",
    "br",
    "strong",
    "em",
    "del",
    "a",
    "h1",
    "blockquote",
    "pre",
    "ul",
    "ol",
    "li",
];

static POLICY: LazyLock<Builder<'static>> = LazyLock::new(|| {
    let mut builder = Builder::empty();
    builder
        .tags(HashSet::from(TAGS))
        .clean_content_tags(HashSet::from(["script", "style"]))
        .add_tag_attributes("a", ["href"])
        .url_schemes(HashSet::from(["http", "https", "mailto"]))
        .url_relative(UrlRelative::Deny)
        .link_rel(Some("noopener noreferrer nofollow"))
        .strip_comments(true);
    builder
});

/// 按 `RichText` 的白名单清洗一段 HTML：只保留 Trix 产出的块与行内元素，`a` 只留
/// `http`、`https`、`mailto` 的 `href` 并补 `rel`，其余标签剥掉外壳保留文本，
/// `script` 与 `style` 连内容一起删除，全部 `class`、`style`、`id` 与 `data-*` 属性都不保留。
pub fn sanitize_html(input: &str) -> String {
    POLICY.clean(input).to_string()
}

#[cfg(test)]
mod tests {
    use super::sanitize_html;

    #[test]
    fn executable_markup_and_attributes_are_removed() {
        let cleaned = sanitize_html(
            "<script>alert(1)</script><img src=x onerror=alert(2)><a href=\"javascript:alert(3)\">x</a>\
             <div class=\"c\" style=\"color:red\" id=\"i\" data-trix-attachment=\"{}\" onclick=\"alert(4)\">y</div>\
             <style>body{}</style><!-- note -->",
        );
        for forbidden in [
            "<script",
            "alert",
            "<img",
            "javascript:",
            "class=",
            "style",
            "id=",
            "data-trix",
            "onclick",
            "<!--",
            "body{}",
        ] {
            assert!(
                !cleaned.contains(forbidden),
                "{forbidden} survived: {cleaned}"
            );
        }
        assert!(cleaned.contains("<div>y</div>"), "{cleaned}");
    }

    #[test]
    fn whitelisted_markup_is_kept_and_links_gain_rel() {
        let input = "<div><strong>a</strong><em>b</em><del>c</del><br></div><h1>t</h1><blockquote>q</blockquote>\
                     <pre>p</pre><ul><li>1</li></ul><ol><li>2</li></ol>";
        assert_eq!(sanitize_html(input), input);
        let link = sanitize_html("<a href=\"https://example.com/x\" target=\"_blank\">go</a>");
        assert_eq!(
            link,
            "<a href=\"https://example.com/x\" rel=\"noopener noreferrer nofollow\">go</a>"
        );
        assert_eq!(
            sanitize_html("<a href=\"/relative\">r</a>"),
            "<a rel=\"noopener noreferrer nofollow\">r</a>"
        );
    }

    #[test]
    fn unknown_tags_keep_their_text() {
        assert_eq!(sanitize_html("<b>Dubai</b><span>x</span>"), "Dubaix");
    }
}

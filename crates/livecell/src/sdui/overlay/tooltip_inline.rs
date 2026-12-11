//! Tooltip 目标元素属性注入：纯文本零包裹模式直接向单根元素写 `data-kxed-tooltip-text`，
//! 内联面板模式向目标根元素写 `aria-describedby`。

use super::OverlayPlacement;
use crate::sdui::{Html, HtmlSpan, ToHtml};
use std::time::Duration;

/// 原生可聚焦的根元素。其他根元素只有调用 `focusable` 才补 `tabindex`，否则一个包着按钮的容器会在 Tab 序列里多出一站。
const FOCUSABLE_TAGS: [&str; 5] = ["a", "button", "input", "select", "textarea"];

/// HTML5 空元素（无闭合标签），判定单根节点时无需配对闭合标签。
const VOID_TAGS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// 在目标单根元素上直接写入 `data-kxed-tooltip-text` 及可选方向/延迟/tabindex；
/// 若目标不是单个 HTML 根元素（纯文本或多兄弟片段）或已带 `data-kxed-tooltip-text`，退化为包一层 `<span class="kxed-tooltip-target">`。
pub(super) fn attach_inline_tooltip(
    target: Html,
    text: &str,
    placement: OverlayPlacement,
    focusable: bool,
    open_delay: Option<Duration>,
    close_delay: Option<Duration>,
) -> Html {
    let markup = target.__rendered();
    if let Some((end, tag)) = single_root_tag(markup) {
        let escaped_text = kxed_utils::text::escape_html_attr(text);
        let needs_tabindex =
            focusable && !FOCUSABLE_TAGS.iter().any(|t| tag.eq_ignore_ascii_case(t));
        let mut output = String::with_capacity(markup.len() + escaped_text.len() + 64);
        output.push_str(&markup[..end]);
        output.push_str(" data-kxed-tooltip-text=\"");
        output.push_str(&escaped_text);
        output.push('"');
        if placement != OverlayPlacement::Top {
            output.push_str(" data-kxed-tooltip-placement=\"");
            output.push_str(placement.token());
            output.push('"');
        }
        if let Some(delay) = open_delay {
            output.push_str(" data-kxed-open-delay=\"");
            output.push_str(&delay.as_millis().to_string());
            output.push('"');
        }
        if let Some(delay) = close_delay {
            output.push_str(" data-kxed-close-delay=\"");
            output.push_str(&delay.as_millis().to_string());
            output.push('"');
        }
        if needs_tabindex {
            output.push_str(" tabindex=\"0\"");
        }
        output.push_str(&markup[end..]);
        return Html::dangerously_from_raw(output).with_assets(target.assets());
    }
    let mut span = HtmlSpan::new()
        .class("kxed-tooltip-target")
        .data("kxed-tooltip-text", text);
    if placement != OverlayPlacement::Top {
        span = span.data("kxed-tooltip-placement", placement.token());
    }
    if let Some(delay) = open_delay {
        span = span.data("kxed-open-delay", delay.as_millis().to_string());
    }
    if let Some(delay) = close_delay {
        span = span.data("kxed-close-delay", delay.as_millis().to_string());
    }
    if focusable {
        span = span.tabindex(0);
    }
    span.child(target).to_html()
}

/// 在目标根元素的开始标签里补 `aria-describedby`。目标是服务端渲染出的受信 HTML，第一个字符就是根元素的 `<`；不是元素（纯文本或空）时包一层 span 承载关联。
pub(super) fn describe(target: Html, id: &str, focusable: bool) -> Html {
    let markup = target.__rendered();
    let tag_end = markup
        .strip_prefix('<')
        .and_then(|rest| {
            rest.find(|character: char| {
                character.is_ascii_whitespace() || character == '>' || character == '/'
            })
        })
        .map(|index| index + 1);
    let tag = tag_end
        .map(|end| &markup[1..end])
        .filter(|tag| !tag.is_empty() && tag.bytes().all(|byte| byte.is_ascii_alphanumeric()));
    let (Some(end), Some(tag)) = (tag_end, tag) else {
        let mut span = HtmlSpan::new()
            .class("kxed-tooltip-target")
            .aria("describedby", id);
        if focusable {
            span = span.tabindex(0);
        }
        return span.child(target).to_html();
    };
    let escaped_id = kxed_utils::text::escape_html_attr(id);
    let needs_tabindex = focusable && !FOCUSABLE_TAGS.iter().any(|t| tag.eq_ignore_ascii_case(t));
    let extra_len = " aria-describedby=\"\"".len()
        + escaped_id.len()
        + if needs_tabindex {
            " tabindex=\"0\"".len()
        } else {
            0
        };
    let mut output = String::with_capacity(markup.len() + extra_len);
    output.push_str(&markup[..end]);
    output.push_str(" aria-describedby=\"");
    output.push_str(&escaped_id);
    output.push('"');
    if needs_tabindex {
        output.push_str(" tabindex=\"0\"");
    }
    output.push_str(&markup[end..]);
    Html::dangerously_from_raw(output).with_assets(target.assets())
}

/// 检查 `markup` 是否恰好由单个 HTML 根元素组成（无尾随兄弟节点、且根开始标签尚未携带 `data-kxed-tooltip-text=`）。
/// 返回 `(tag_end, tag_name)` 供直接向根开始标签注入属性。
fn single_root_tag(markup: &str) -> Option<(usize, &str)> {
    let bytes = markup.as_bytes();
    if bytes.first().copied() != Some(b'<') {
        return None;
    }
    let rest = &markup[1..];
    let rel_end = rest.find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')?;
    let tag = &rest[..rel_end];
    if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let tag_end = rel_end + 1;
    let open_end = find_tag_close(bytes, tag_end)?;
    if markup[tag_end..open_end].contains("data-kxed-tooltip-text=") {
        return None;
    }
    let self_closing = open_end > tag_end && bytes[open_end - 1] == b'/';
    if self_closing || VOID_TAGS.iter().any(|v| tag.eq_ignore_ascii_case(v)) {
        return (open_end + 1 == bytes.len()).then_some((tag_end, tag));
    }
    let mut depth = 1usize;
    let mut pos = open_end + 1;
    while pos < bytes.len() {
        let lt = markup[pos..].find('<')?;
        pos += lt;
        let next = bytes.get(pos + 1).copied()?;
        if next == b'/' {
            let name_start = pos + 2;
            let close_end = find_tag_close(bytes, name_start)?;
            let close_name = markup[name_start..close_end].trim();
            if close_name.eq_ignore_ascii_case(tag) {
                depth -= 1;
                if depth == 0 {
                    return (close_end + 1 == bytes.len()).then_some((tag_end, tag));
                }
            }
            pos = close_end + 1;
        } else if next == b'!' || next == b'?' {
            let close_end = find_tag_close(bytes, pos + 2)?;
            pos = close_end + 1;
        } else {
            let name_start = pos + 1;
            let name_rel_end = markup[name_start..]
                .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')?;
            let open_name = &markup[name_start..name_start + name_rel_end];
            let close_end = find_tag_close(bytes, name_start + name_rel_end)?;
            let is_self_close = close_end > name_start && bytes[close_end - 1] == b'/';
            if !is_self_close && open_name.eq_ignore_ascii_case(tag) {
                depth += 1;
            }
            pos = close_end + 1;
        }
    }
    None
}

/// 跳过开始/结束标签中的属性引号，返回匹配 `>` 的字节索引。
fn find_tag_close(bytes: &[u8], mut pos: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while pos < bytes.len() {
        let b = bytes[pos];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(pos);
        }
        pos += 1;
    }
    None
}

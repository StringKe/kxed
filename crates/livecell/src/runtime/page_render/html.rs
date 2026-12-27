//! HTML 低层扫描与实体解码工具，供属性差分与锚点扫描器共用。

use std::hash::{Hash, Hasher};

/// ASCII 大小写无关的零分配哈希键，用于大属性列表的 O(1) 查重与双向匹配。
#[derive(Copy, Clone)]
pub(super) struct AsciiCi<'a>(pub(super) &'a str);

impl PartialEq for AsciiCi<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(other.0)
    }
}

impl Eq for AsciiCi<'_> {}

impl Hash for AsciiCi<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for &b in self.0.as_bytes() {
            state.write_u8(b.to_ascii_lowercase());
        }
        state.write_u8(0xff);
    }
}

/// 按 HTML5 标签名边界读取完整标签名（含自定义元素的 `-` 等字符），直到空白、`/` 或 `>`。
pub(super) fn read_tag_name(html: &str, name_start: usize) -> &str {
    let bytes = html.as_bytes();
    let mut end = name_start;
    while end < bytes.len()
        && !bytes[end].is_ascii_whitespace()
        && !matches!(bytes[end], b'/' | b'>')
    {
        end += 1;
    }
    &html[name_start..end]
}

/// 从 `<!--` 完整 4 字节之后查找闭合 `-->`，返回注释体与闭合后的偏移；无法配对时返回 `None`。
pub(super) fn split_html_comment(rest: &str) -> Option<(&str, usize)> {
    let after_open = rest.strip_prefix("<!--")?;
    let end_rel = after_open.find("-->")?;
    Some((&after_open[..end_rel], 4 + end_rel + 3))
}

/// 严格解码基础 XML 实体与安全数值实体；遇到命名实体（如 `&nbsp;`）、Windows-1252 映射区、
/// `&#0;` 或未转义 `&` 时返回 `None`，通知上层回退 `Effect::Morph` 交给浏览器原生 HTML5 解析器。
pub(super) fn html_unescape(raw: &str) -> Option<String> {
    if !raw.contains('&') {
        return Some(raw.to_owned());
    }
    let mut out = String::with_capacity(raw.len());
    let mut cursor = 0;
    while let Some(rel) = raw[cursor..].find('&') {
        let start = cursor + rel;
        out.push_str(&raw[cursor..start]);
        let rest = &raw[start + 1..];
        let semi = rest.find(';')?;
        let entity = &rest[..semi];
        let ch = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ if entity.starts_with('#') => {
                let num = &entity[1..];
                let code = if let Some(hex) = num.strip_prefix(['x', 'X']) {
                    if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return None;
                    }
                    u32::from_str_radix(hex, 16).ok()?
                } else {
                    if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    num.parse::<u32>().ok()?
                };
                if code == 0 || (0x80..=0x9F).contains(&code) {
                    return None;
                }
                char::from_u32(code)?
            }
            _ => return None,
        };
        out.push(ch);
        cursor = start + 1 + semi + 1;
    }
    out.push_str(&raw[cursor..]);
    Some(out)
}

/// 启用脚本的浏览器按原始文本/RCDATA 解析的标签闭合前缀，避免服务端误扫其内部锚点导致槽位错位。
pub(super) fn raw_text_close_tag(tag: &str) -> Option<&'static str> {
    if tag.eq_ignore_ascii_case("script") {
        Some("</script")
    } else if tag.eq_ignore_ascii_case("style") {
        Some("</style")
    } else if tag.eq_ignore_ascii_case("textarea") {
        Some("</textarea")
    } else if tag.eq_ignore_ascii_case("title") {
        Some("</title")
    } else if tag.eq_ignore_ascii_case("noscript") {
        Some("</noscript")
    } else if tag.eq_ignore_ascii_case("iframe") {
        Some("</iframe")
    } else if tag.eq_ignore_ascii_case("noembed") {
        Some("</noembed")
    } else if tag.eq_ignore_ascii_case("noframes") {
        Some("</noframes")
    } else if tag.eq_ignore_ascii_case("xmp") {
        Some("</xmp")
    } else {
        None
    }
}

pub(super) fn is_void_tag(tag: &str) -> bool {
    tag.eq_ignore_ascii_case("area")
        || tag.eq_ignore_ascii_case("base")
        || tag.eq_ignore_ascii_case("br")
        || tag.eq_ignore_ascii_case("col")
        || tag.eq_ignore_ascii_case("embed")
        || tag.eq_ignore_ascii_case("hr")
        || tag.eq_ignore_ascii_case("img")
        || tag.eq_ignore_ascii_case("input")
        || tag.eq_ignore_ascii_case("link")
        || tag.eq_ignore_ascii_case("meta")
        || tag.eq_ignore_ascii_case("param")
        || tag.eq_ignore_ascii_case("source")
        || tag.eq_ignore_ascii_case("track")
        || tag.eq_ignore_ascii_case("wbr")
}

pub(super) fn find_case_insensitive(haystack: &str, needle_lower: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    'outer: for i in 0..=h.len() - n.len() {
        for j in 0..n.len() {
            if h[i + j].to_ascii_lowercase() != n[j] {
                continue 'outer;
            }
        }
        return Some(i);
    }
    None
}

pub(super) fn find_tag_end(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut i = 1usize;
    let mut quote: u8 = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

pub(super) fn skip_raw_text_body(
    html: &str,
    body_start: usize,
    close_needle: &str,
) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut search = body_start;
    while search < bytes.len() {
        let close_rel = find_case_insensitive(&html[search..], close_needle)?;
        let close_start = search + close_rel;
        let after_name = close_start + close_needle.len();
        if bytes
            .get(after_name)
            .is_some_and(|b| matches!(b, b'>' | b'/') || b.is_ascii_whitespace())
        {
            let close_gt = html[after_name..].find('>')?;
            return Some(after_name + close_gt + 1);
        }
        search = after_name;
    }
    None
}

/// 在同一 DOM 元素深度查找与 `<!--kx:t-->` / `<!--kx:t:N-->` 配对的闭合注释，与浏览器 `findMatchingTextEnd` 保持严格一致。
pub(super) fn find_matching_text_end(
    html: &str,
    after_open: usize,
    raw_id: &str,
) -> Option<(usize, usize)> {
    let bytes = html.as_bytes();
    let mut cursor = after_open;
    let mut el_depth = 0usize;
    let mut t_depth = 1usize;

    while cursor < bytes.len() {
        let rel = html[cursor..].find('<')?;
        let pos = cursor + rel;
        let rest = &html[pos..];

        if rest.starts_with("<!--") {
            let (data, consumed) = split_html_comment(rest)?;
            let next_after = pos + consumed;
            if el_depth == 0 {
                if data == "kx:t" || data.starts_with("kx:t:") {
                    t_depth += 1;
                } else if data == "/kx:t" || data.starts_with("/kx:t:") {
                    t_depth -= 1;
                    if t_depth == 0 {
                        let matched = if raw_id.is_empty() {
                            true
                        } else {
                            data == "/kx:t" || data.strip_prefix("/kx:t:") == Some(raw_id)
                        };
                        return matched.then_some((pos, next_after));
                    }
                }
            }
            cursor = next_after;
            continue;
        }

        if rest.starts_with("</") {
            let gt = find_tag_end(rest)?;
            if el_depth == 0 {
                return None;
            }
            el_depth -= 1;
            cursor = pos + gt + 1;
            continue;
        }

        if bytes.get(pos + 1).is_some_and(|b| b.is_ascii_alphabetic()) {
            let tag_name = read_tag_name(html, pos + 1);
            let open_gt = find_tag_end(rest)?;
            let tag_open = &rest[..=open_gt];
            let self_closing = tag_open[..open_gt].trim_end().ends_with('/');
            if let Some(close_needle) = raw_text_close_tag(tag_name) {
                cursor = skip_raw_text_body(html, pos + open_gt + 1, close_needle)?;
                continue;
            }
            if !self_closing && !is_void_tag(tag_name) {
                el_depth += 1;
            }
            cursor = pos + open_gt + 1;
            continue;
        }

        cursor = pos + 1;
    }

    None
}

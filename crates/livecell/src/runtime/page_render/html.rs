//! HTML 低层扫描与实体解码工具，供属性差分与锚点扫描器共用。

pub(super) fn html_unescape(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut cursor = 0;
    while let Some(rel) = raw[cursor..].find('&') {
        let start = cursor + rel;
        out.push_str(&raw[cursor..start]);
        let rest = &raw[start + 1..];
        if let Some(semi) = rest.find(';') {
            let entity = &rest[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with('#') => {
                    let num = &entity[1..];
                    let code = if let Some(hex) = num.strip_prefix(['x', 'X']) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        num.parse::<u32>().ok()
                    };
                    code.and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                cursor = start + 1 + semi + 1;
                continue;
            }
        }
        out.push('&');
        cursor = start + 1;
    }
    out.push_str(&raw[cursor..]);
    out
}

pub(super) fn raw_text_close_tag(tag_lower: &str) -> Option<&'static str> {
    match tag_lower {
        "script" => Some("</script"),
        "style" => Some("</style"),
        "textarea" => Some("</textarea"),
        "title" => Some("</title"),
        _ => None,
    }
}

pub(super) fn is_void_tag(tag_lower: &str) -> bool {
    matches!(
        tag_lower,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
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
    let close_rel = find_case_insensitive(&html[body_start..], close_needle)?;
    let close_start = body_start + close_rel;
    let close_gt = html[close_start..].find('>')?;
    Some(close_start + close_gt + 1)
}

/// 在同一 DOM 元素深度查找与 `<!--kx:t-->` / `<!--kx:t:N-->` 配对的闭合注释，与浏览器 `findMatchingTextEnd` 保持严格一致。
pub(super) fn find_matching_text_end(
    html: &str,
    after_open: usize,
    raw_id: &str,
) -> Option<(usize, usize)> {
    let bytes = html.as_bytes();
    let explicit_close = (!raw_id.is_empty()).then(|| format!("<!--/kx:t:{raw_id}-->"));
    let mut cursor = after_open;
    let mut el_depth = 0usize;
    let mut t_depth = 1usize;

    while cursor < bytes.len() {
        let rel = html[cursor..].find('<')?;
        let pos = cursor + rel;
        let rest = &html[pos..];

        if rest.starts_with("<!--") {
            let comment_end = rest.find("-->")?;
            let next_after = pos + comment_end + 3;
            if el_depth == 0 {
                let data = &rest[4..comment_end];
                if data == "kx:t" || data.starts_with("kx:t:") {
                    t_depth += 1;
                } else if data == "/kx:t" || data.starts_with("/kx:t:") {
                    t_depth -= 1;
                    if t_depth == 0 {
                        let matched = match &explicit_close {
                            Some(exp) => &html[pos..next_after] == exp.as_str() || data == "/kx:t",
                            None => true,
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
            let mut tag_end = pos + 1;
            while tag_end < bytes.len() && bytes[tag_end].is_ascii_alphanumeric() {
                tag_end += 1;
            }
            let open_gt = find_tag_end(rest)?;
            let tag_open = &rest[..=open_gt];
            let tag_lower = html[pos + 1..tag_end].to_ascii_lowercase();
            let self_closing = tag_open[..open_gt].trim_end().ends_with('/');
            if let Some(close_needle) = raw_text_close_tag(&tag_lower) {
                cursor = skip_raw_text_body(html, pos + open_gt + 1, close_needle)?;
                continue;
            }
            if !self_closing && !is_void_tag(&tag_lower) {
                el_depth += 1;
            }
            cursor = pos + open_gt + 1;
            continue;
        }

        cursor = pos + 1;
    }

    None
}

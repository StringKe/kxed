//! 入站 morph HTML 的结构检查：typed HTML 与 SDUI 组件不产出可执行标记，组成员送来的 morph 带脚本类元素、内联事件属性或脚本 URL 时整帧拒绝；Alpine 指令属于正常渲染产物，不在此列。
//! 与浏览器 tokenizer 可能存在分歧的写法（注释、声明、未闭合标签、raw text 内的 `<`）一律拒绝。

const FORBIDDEN_TAGS: [&str; 7] = [
    "script", "base", "meta", "link", "iframe", "object", "embed",
];
const RAW_TEXT_TAGS: [&str; 8] = [
    "style",
    "textarea",
    "title",
    "xmp",
    "noscript",
    "noembed",
    "noframes",
    "plaintext",
];
const URL_ATTRIBUTES: [&str; 7] = [
    "href",
    "src",
    "action",
    "formaction",
    "xlink:href",
    "data",
    "form",
];

pub(crate) fn check_markup(html: &str) -> Result<(), &'static str> {
    if html.contains('\0') {
        return Err("NUL character");
    }
    let bytes = html.as_bytes();
    let mut cursor = 0;
    while let Some(offset) = html[cursor..].find('<') {
        let start = cursor + offset + 1;
        cursor = match bytes.get(start) {
            Some(b'!') => match skip_kxed_anchor(html, start) {
                Some(after) => after,
                None => return Err("comment or declaration"),
            },
            Some(b'?') => return Err("comment or declaration"),
            Some(byte) if byte.is_ascii_alphabetic() => check_tag(html, start, false)?,
            Some(b'/') => match bytes.get(start + 1) {
                Some(byte) if byte.is_ascii_alphabetic() => check_tag(html, start + 1, true)?,
                _ => return Err("malformed end tag"),
            },
            _ => start,
        };
    }
    Ok(())
}

/// 仅放行 `kxed-view` 编译期 `view!` 产出的严格注释锚点（`<!--kx:t-->`、`<!--/kx:t-->`、`<!--kx:b:*-->`、`<!--kx:k:*-->`），
/// 其余一切注释与声明继续拒绝，避免与浏览器 tokenizer 产生分歧。
fn skip_kxed_anchor(html: &str, start: usize) -> Option<usize> {
    let rest = html.get(start..)?;
    let after_open = rest.strip_prefix("!--")?;
    let end = after_open.find("-->")?;
    let body = &after_open[..end];
    if body.contains("--") {
        return None;
    }
    let inner = body
        .strip_prefix("kx:")
        .or_else(|| body.strip_prefix("/kx:"))?;
    if inner.is_empty()
        || !inner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-'))
    {
        return None;
    }
    Some(start + 3 + end + 3)
}

/// `start` 指向标签名首字母，返回 `>` 之后的位置；属性切分按 HTML 规范的 tokenizer 状态走。
/// 结束标签的属性浏览器会丢弃，但引号里的 `>` 同样不结束标签，所以按同一状态机切分。
fn check_tag(html: &str, start: usize, end_tag: bool) -> Result<usize, &'static str> {
    let bytes = html.as_bytes();
    let mut cursor = start;
    while cursor < bytes.len() && !ends_tag_name(bytes[cursor]) {
        cursor += 1;
    }
    let name = html[start..cursor].to_ascii_lowercase();
    if !end_tag && FORBIDDEN_TAGS.contains(&name.as_str()) {
        return Err("forbidden element");
    }
    loop {
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'/')
        {
            cursor += 1;
        }
        match bytes.get(cursor) {
            None => return Err("unterminated tag"),
            Some(b'>') => break,
            Some(_) => {}
        }
        let name_start = cursor;
        cursor += 1;
        while cursor < bytes.len() && !ends_attribute_name(bytes[cursor]) {
            cursor += 1;
        }
        let attribute = html[name_start..cursor].to_ascii_lowercase();
        cursor = skip_whitespace(bytes, cursor);
        let mut value = "";
        if bytes.get(cursor) == Some(&b'=') {
            (value, cursor) = read_value(html, skip_whitespace(bytes, cursor + 1))?;
        }
        check_attribute(&attribute, value)?;
    }
    let after = cursor + 1;
    if !end_tag && RAW_TEXT_TAGS.contains(&name.as_str()) {
        return skip_raw_text(html, after, &name);
    }
    Ok(after)
}

fn ends_tag_name(byte: u8) -> bool {
    byte.is_ascii_whitespace() || byte == b'/' || byte == b'>'
}

fn ends_attribute_name(byte: u8) -> bool {
    ends_tag_name(byte) || byte == b'='
}

fn skip_whitespace(bytes: &[u8], mut cursor: usize) -> usize {
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    cursor
}

fn read_value(html: &str, start: usize) -> Result<(&str, usize), &'static str> {
    let bytes = html.as_bytes();
    if let Some(&quote) = bytes
        .get(start)
        .filter(|byte| matches!(**byte, b'"' | b'\''))
    {
        let length = html[start + 1..]
            .find(char::from(quote))
            .ok_or("unterminated attribute value")?;
        let end = start + 1 + length;
        return Ok((&html[start + 1..end], end + 1));
    }
    let mut end = start;
    while end < bytes.len() && !bytes[end].is_ascii_whitespace() && bytes[end] != b'>' {
        end += 1;
    }
    Ok((&html[start..end], end))
}

fn check_attribute(name: &str, value: &str) -> Result<(), &'static str> {
    // 动态绑定在运行期按表达式结果写属性与 innerHTML，值检查拦不住；不带目标的 `x-bind`/`v-bind` 展开对象，目标无从得知。
    if matches!(name, "x-bind" | "v-bind") {
        return Err("Alpine object binding");
    }
    if matches!(name.split('.').next(), Some("x-html" | "v-html")) {
        return Err("Alpine HTML injection");
    }
    if let Some(bound) = name
        .strip_prefix("x-bind:")
        .or_else(|| name.strip_prefix("v-bind:"))
        .or_else(|| name.strip_prefix(':'))
    {
        let target = bound.split('.').next().unwrap_or_default();
        let sensitive = target.starts_with("on")
            || matches!(target, "srcdoc" | "attributename")
            || URL_ATTRIBUTES.contains(&target);
        return if sensitive {
            Err("Alpine binding to a script-capable attribute")
        } else {
            Ok(())
        };
    }
    if name.len() > 2 && name.starts_with("on") {
        return Err("inline event handler");
    }
    if name == "srcdoc" {
        return Err("srcdoc document");
    }
    if name == "attributename" {
        let target = value.trim().to_ascii_lowercase();
        let sensitive = target.is_empty()
            || target.contains('&')
            || target.starts_with("on")
            || target == "srcdoc"
            || URL_ATTRIBUTES.contains(&target.as_str());
        if sensitive {
            return Err("animated URL attribute");
        }
    }
    if URL_ATTRIBUTES.contains(&name) && script_scheme(value) {
        return Err("script URL");
    }
    Ok(())
}

/// 按 URL 解析器的做法去掉首尾 C0 与空格、删除 tab 与换行后取 scheme；scheme 段里出现字符引用时不做解码，直接按可疑拒绝。
fn script_scheme(value: &str) -> bool {
    let mut scheme = String::new();
    for character in value
        .trim_matches(|character: char| character <= ' ')
        .chars()
    {
        match character {
            '\t' | '\n' | '\r' => {}
            ':' => return matches!(scheme.as_str(), "javascript" | "vbscript"),
            '/' | '?' | '#' => return false,
            '&' => return true,
            other => scheme.push(other.to_ascii_lowercase()),
        }
    }
    false
}

/// raw text 元素里浏览器不切标签，本检查看不到其中的属性，正文只允许不含 `<`，第一个 `<` 必须是本元素的结束标签；svg 内的 `style` 同样受此规则约束。
fn skip_raw_text(html: &str, start: usize, name: &str) -> Result<usize, &'static str> {
    let rest = &html.as_bytes()[start..];
    let end = rest
        .iter()
        .position(|byte| *byte == b'<')
        .ok_or("unterminated raw text element")?;
    let close = &rest[end..];
    let length = name.len();
    let closes = close.len() > length + 2
        && close.starts_with(b"</")
        && close[2..2 + length].eq_ignore_ascii_case(name.as_bytes())
        && ends_tag_name(close[2 + length]);
    if !closes {
        return Err("markup inside raw text element");
    }
    Ok(start + end)
}

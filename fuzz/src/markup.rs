//! 服务端写出的 HTML 片段的白名单检查：标签、属性与链接 scheme 都只能落在给定集合内。

pub(crate) struct Whitelist {
    pub(crate) tags: &'static [&'static str],
    pub(crate) attributes: &'static [&'static str],
    /// 属性名与唯一允许的取值，例如清洗器补上的 `rel`。
    pub(crate) fixed: &'static [(&'static str, &'static str)],
    pub(crate) relative_urls: bool,
}

const SCHEMES: &[&str] = &["http", "https", "mailto"];

/// `RichTextDoc::to_html` 的全部标签与属性；图片与目标链接的地址由调用方解析，调用方给的是站内相对地址。
pub(crate) const RICH_TEXT: Whitelist = Whitelist {
    tags: &[
        "a",
        "blockquote",
        "br",
        "code",
        "div",
        "em",
        "h2",
        "h3",
        "img",
        "li",
        "ol",
        "p",
        "pre",
        "s",
        "span",
        "strong",
        "table",
        "tbody",
        "td",
        "th",
        "tr",
        "u",
        "ul",
    ],
    attributes: &[
        "alt",
        "data-kxed-line-height",
        "data-kxed-table",
        "data-kxed-text-align",
        "data-kxed-text-background",
        "data-kxed-text-color",
        "data-kxed-text-size",
        "dir",
        "height",
        "href",
        "src",
        "start",
        "width",
    ],
    fixed: &[
        ("rel", "noopener noreferrer nofollow"),
        ("loading", "lazy"),
        ("decoding", "async"),
    ],
    relative_urls: true,
};

/// 文本里的 `<` 都由 writer 转义，未转义的 `<` 一定开启 writer 写出的标签；属性值一律带双引号。
pub(crate) fn check_markup(html: &str, whitelist: &Whitelist) {
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        rest = check_tag(&rest[open + 1..], html, whitelist);
    }
}

fn check_tag<'a>(tag: &'a str, html: &str, whitelist: &Whitelist) -> &'a str {
    let tag = tag.strip_prefix('/').unwrap_or(tag);
    let name_end = tag
        .find(|character: char| !character.is_ascii_alphanumeric())
        .unwrap_or(tag.len());
    assert!(
        whitelist.tags.contains(&&tag[..name_end]),
        "unexpected tag in {html}"
    );
    let mut rest = &tag[name_end..];
    loop {
        rest = rest.trim_start_matches([' ', '/']);
        if let Some(after) = rest.strip_prefix('>') {
            return after;
        }
        let name_end = rest
            .find(['=', ' ', '>'])
            .unwrap_or_else(|| panic!("unterminated tag in {html}"));
        let (name, after) = rest.split_at(name_end);
        // 没有 `=` 的是无值属性，取值按空串核对。
        let (value, after) = match after.strip_prefix('=') {
            None => ("", after),
            Some(quoted) => quoted
                .strip_prefix('"')
                .and_then(|quoted| quoted.split_once('"'))
                .unwrap_or_else(|| panic!("malformed attribute in {html}")),
        };
        match whitelist.fixed.iter().find(|(fixed, _)| *fixed == name) {
            Some((_, expected)) => assert_eq!(value, *expected, "unexpected {name} in {html}"),
            None => assert!(
                whitelist.attributes.contains(&name),
                "unexpected attribute {name:?} in {html}"
            ),
        }
        if name == "href" || name == "src" {
            assert!(
                navigable(value, whitelist.relative_urls),
                "unsafe {name}=\"{value}\" in {html}"
            );
        }
        rest = after;
    }
}

/// 浏览器先解属性里的实体，再去掉首尾 C0 与空格及其中的 tab 和换行；冒号前全是 scheme 字符且以字母开头时才算 scheme。
fn navigable(value: &str, relative_urls: bool) -> bool {
    let decoded = decode_entities(value);
    let url: String = decoded
        .trim_matches(|character: char| character <= ' ')
        .chars()
        .filter(|character| !matches!(character, '\t' | '\n' | '\r'))
        .collect();
    let scheme_end = url.find(|character: char| {
        !(character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.'))
    });
    match scheme_end {
        Some(end)
            if end > 0
                && url[end..].starts_with(':')
                && url.starts_with(|character: char| character.is_ascii_alphabetic()) =>
        {
            SCHEMES.contains(&url[..end].to_ascii_lowercase().as_str())
        }
        _ => relative_urls,
    }
}

fn decode_entities(value: &str) -> String {
    let mut decoded = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(amp) = rest.find('&') {
        decoded.push_str(&rest[..amp]);
        rest = &rest[amp..];
        match rest
            .find(';')
            .and_then(|end| entity(&rest[1..end]).map(|character| (character, end)))
        {
            Some((character, end)) => {
                decoded.push(character);
                rest = &rest[end + 1..];
            }
            None => {
                decoded.push('&');
                rest = &rest[1..];
            }
        }
    }
    decoded.push_str(rest);
    decoded
}

fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        _ => name
            .strip_prefix("#x")
            .or_else(|| name.strip_prefix("#X"))
            .map(|hex| u32::from_str_radix(hex, 16))
            .or_else(|| name.strip_prefix('#').map(str::parse::<u32>))?
            .ok()
            .and_then(char::from_u32),
    }
}

//! SDUI 里由浏览器或用户直接决定的输入：Markdown 源文本，以及表格游标分页回传的 cursor token。

use kxed_livecell_sdui::{
    markdown_to_html, MemoryRecords, RecordError, RecordPage, RecordSource, SortDirection,
    TableGroup, TableQuery, TableSort,
};
use serde_json::json;
use std::future::Future;
use std::task::{Context, Poll, Waker};

const TAGS: &[&str] = &[
    "a",
    "blockquote",
    "br",
    "code",
    "dd",
    "del",
    "div",
    "dl",
    "dt",
    "em",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "img",
    "input",
    "li",
    "ol",
    "p",
    "pre",
    "span",
    "strong",
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "th",
    "thead",
    "tr",
    "ul",
];
const ATTRIBUTES: &[&str] = &[
    "alt", "checked", "class", "disabled", "href", "id", "src", "start", "style", "title", "type",
];
const SCHEMES: &[&str] = &["http", "https", "mailto"];

/// 渲染结果只能含 writer 自己的标签与属性，链接与图片地址按浏览器的解析方式不能落到 http、https、mailto 以外的 scheme。
pub fn sdui_markdown(data: &[u8]) -> bool {
    let Ok(source) = std::str::from_utf8(data) else {
        return false;
    };
    let html = markdown_to_html(source);
    let mut rest = html.as_str();
    while let Some(open) = rest.find('<') {
        rest = check_tag(&rest[open + 1..], &html);
    }
    !html.is_empty()
}

/// 文本里的 `<` 都由 writer 转义，未转义的 `<` 一定开启 writer 写出的标签。
fn check_tag<'a>(tag: &'a str, html: &str) -> &'a str {
    let tag = tag.strip_prefix('/').unwrap_or(tag);
    let name_end = tag
        .find(|character: char| !character.is_ascii_alphanumeric())
        .unwrap_or(tag.len());
    assert!(TAGS.contains(&&tag[..name_end]), "unexpected tag in {html}");
    let mut rest = &tag[name_end..];
    loop {
        rest = rest.trim_start_matches([' ', '/']);
        if let Some(after) = rest.strip_prefix('>') {
            return after;
        }
        let (name, quoted) = rest
            .split_once("=\"")
            .unwrap_or_else(|| panic!("malformed attribute in {html}"));
        assert!(
            ATTRIBUTES.contains(&name),
            "unexpected attribute {name:?} in {html}"
        );
        let (value, after) = quoted
            .split_once('"')
            .unwrap_or_else(|| panic!("unterminated attribute in {html}"));
        if name == "href" || name == "src" {
            assert!(navigable(value), "unsafe {name}=\"{value}\" in {html}");
        }
        rest = after;
    }
}

/// 浏览器先解属性里的实体，再去掉首尾 C0 与空格及其中的 tab 和换行；冒号前全是 scheme 字符且以字母开头时才算 scheme。
fn navigable(value: &str) -> bool {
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
        _ => true,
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

fn records() -> MemoryRecords {
    MemoryRecords::new([
        json!({"id": 1, "team": "red", "score": 3}),
        json!({"id": "b", "team": "blue", "score": null}),
        json!({"id": 3, "team": "red", "score": "x"}),
        json!({"id": true, "team": null, "score": 1.5}),
        json!({"id": "e", "team": "blue", "score": [1]}),
        json!({"id": 6, "score": -2}),
    ])
}

/// 首字节的各位选排序方向、是否按 score 排序、每页条数与是否按 team 分组。
fn cursor_query(shape: u8, cursor: Option<String>) -> TableQuery {
    let direction = if shape & 1 == 0 {
        SortDirection::Ascending
    } else {
        SortDirection::Descending
    };
    let mut query = TableQuery::new().with_per_page(u32::from((shape >> 2) & 3) + 1);
    if shape & 2 != 0 {
        query = query.with_sort(TableSort::new("score", direction));
    }
    if shape & 16 != 0 {
        query = query.with_group(TableGroup::new("team", direction));
    }
    query.set_cursor(cursor);
    query
}

fn load(shape: u8, cursor: Option<String>) -> Result<RecordPage, RecordError> {
    let query = cursor_query(shape, cursor);
    let records = records();
    let mut future = records.load(&query);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(page) => page,
        Poll::Pending => panic!("memory records resolve without waiting"),
    }
}

/// 首字节选查询形状，其余是 cursor token。任意 token 只能得到一页或错误；得到的一页给出的游标必须能继续翻页。
pub fn sdui_table_cursor(data: &[u8]) -> bool {
    let Some((&shape, token)) = data.split_first() else {
        return false;
    };
    let Ok(token) = std::str::from_utf8(token) else {
        return false;
    };
    let Ok(page) = load(shape, Some(token.to_owned())) else {
        return false;
    };
    for cursor in page
        .cursors()
        .into_iter()
        .flat_map(|cursors| [cursors.previous(), cursors.next()])
        .flatten()
    {
        load(shape, Some(cursor.to_owned())).expect("a cursor issued by a page is accepted");
    }
    !token.is_empty()
}

pub(crate) fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut seeds = Vec::new();
    for text in [
        "# Title\n\n[link](https://e.test \"t\") ![logo](/a.png) <mail@e.test>",
        "- [x] done\n- [ ] todo\n\n3. third\n\n| a | b |\n|:-|-:|\n| 1 | ~~2~~ |",
        "text[^1]\n\n[^1]: note\n\n> quote\n\n```rust\nfn main() {}\n```",
        "[x](javascript:alert(1)) <script>alert(1)</script> ![i](data:image/png,x)",
    ] {
        seeds.push(("sdui_markdown", text.as_bytes().to_vec()));
    }
    for shape in [0b0_0110, 0b1_0011, 0b0_0000] {
        let first = load(shape, None).expect("the first page loads");
        let next = first
            .cursors()
            .and_then(|cursors| cursors.next())
            .expect("six records span more than one page");
        let mut seed = vec![shape];
        seed.extend_from_slice(next.as_bytes());
        seeds.push(("sdui_table_cursor", seed));
    }
    seeds
}

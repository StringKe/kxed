//! SDUI 里由浏览器或用户直接决定的输入：Markdown 源文本、富文本文档 JSON、待清洗的 HTML 片段，以及表格游标分页回传的 cursor token。

use crate::markup::{check_markup, Whitelist};
use kxed_livecell::sdui::{
    markdown_to_html, sanitize_html, MemoryRecords, RecordError, RecordPage, RecordSource,
    RichTextDoc, RichTextRules, RichTextTool, SortDirection, TableGroup, TableQuery, TableSort,
};
use serde_json::{json, Value};
use std::future::Future;
use std::task::{Context, Poll, Waker};

const MARKDOWN_TAGS: &[&str] = &[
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
const MARKDOWN: Whitelist = Whitelist {
    tags: MARKDOWN_TAGS,
    attributes: &[
        "alt", "checked", "class", "disabled", "href", "id", "src", "start", "style", "title",
        "type",
    ],
    fixed: &[],
    relative_urls: true,
};

/// `RichTextDoc::to_html` 的全部标签与属性；图片与目标链接的地址由调用方解析，本文件给的是站内相对地址。
const RICH_TEXT: Whitelist = Whitelist {
    tags: &[
        "a",
        "blockquote",
        "br",
        "code",
        "em",
        "h2",
        "h3",
        "img",
        "li",
        "ol",
        "p",
        "pre",
        "s",
        "strong",
        "ul",
    ],
    attributes: &["alt", "dir", "height", "href", "src", "start", "width"],
    fixed: &[
        ("rel", "noopener noreferrer nofollow"),
        ("loading", "lazy"),
        ("decoding", "async"),
    ],
    relative_urls: true,
};

/// 与 `sanitize_html` 的策略一致：12 个排版标签，`a` 只有绝对地址的 `href` 与固定的 `rel`。
const SANITIZED: Whitelist = Whitelist {
    tags: &[
        "a",
        "blockquote",
        "br",
        "del",
        "div",
        "em",
        "h1",
        "li",
        "ol",
        "pre",
        "strong",
        "ul",
    ],
    attributes: &["href"],
    fixed: &[("rel", "noopener noreferrer nofollow")],
    relative_urls: false,
};

/// 渲染结果只能含 writer 自己的标签与属性，链接与图片地址按浏览器的解析方式不能落到 http、https、mailto 以外的 scheme。
/// 唯一会写 id 的是脚注，id 只能是固定前缀加十六进制，用户输入抢不到页面上应用自己的 id。
pub fn sdui_markdown(data: &[u8]) -> bool {
    let Ok(source) = std::str::from_utf8(data) else {
        return false;
    };
    let html = markdown_to_html(source);
    check_markup(&html, &MARKDOWN);
    for (start, _) in html.match_indices(" id=\"") {
        let value = &html[start + 5..];
        let value = &value[..value.find('"').expect("the writer closes every attribute")];
        let hex = value
            .strip_prefix("kxed-fn-")
            .unwrap_or_else(|| panic!("element id {value:?} lacks the footnote prefix"));
        assert!(
            !hex.is_empty()
                && hex
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
            "footnote id {value:?} is not lowercase hex"
        );
    }
    !html.is_empty()
}

/// 清洗结果只含白名单里的标签与属性；浏览器重新解析可能改变树形，所以再清洗一次的结果同样要落在白名单内。
pub fn sdui_sanitize_html(data: &[u8]) -> bool {
    let Ok(source) = std::str::from_utf8(data) else {
        return false;
    };
    let cleaned = sanitize_html(source);
    check_markup(&cleaned, &SANITIZED);
    check_markup(&sanitize_html(&cleaned), &SANITIZED);
    !cleaned.is_empty()
}

/// 首字节除以 3 的余数选规则：全部工具、默认工具、单个工具（商选是哪一个）。
fn rich_text_rules(selector: u8) -> RichTextRules {
    let mut tools = RichTextTool::DEFAULT.to_vec();
    tools.push(RichTextTool::Image);
    match selector % 3 {
        0 => RichTextRules::all(),
        1 => RichTextRules::new(RichTextTool::DEFAULT),
        _ => RichTextRules::new(&[tools[usize::from(selector / 3) % tools.len()]]),
    }
}

/// 首字节选规则，其余是文档 JSON。任意 JSON 只能得到一份文档或一个错误；得到的文档转出的 HTML 只含固定的标签与属性
/// （文字已全部转义，多出来的 `<` 就是漏转义），链接协议落在白名单内，几个读取方法彼此一致。
pub fn sdui_rich_text(data: &[u8]) -> bool {
    let Some((&selector, json)) = data.split_first() else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<Value>(json) else {
        return false;
    };
    let Ok(doc) = RichTextDoc::parse(&value, &rich_text_rules(selector)) else {
        return false;
    };
    // 长度为奇数的 token 与目标解析不出地址，图片省略与链接只剩文字的两条路径都走得到。
    let image_url = |token: &str| {
        token
            .len()
            .is_multiple_of(2)
            .then(|| format!("/media/{token}"))
    };
    let target_url = |target: &str| {
        target
            .len()
            .is_multiple_of(2)
            .then(|| format!("/go/{target}"))
    };
    let html = doc.to_html(&image_url, &target_url);
    assert_eq!(html, doc.to_html(&image_url, &target_url));
    check_markup(&html, &RICH_TEXT);
    let plain = doc.plain_text();
    let spaces_only = plain
        .chars()
        .all(|glyph| glyph.is_whitespace() || glyph == '\u{feff}');
    assert_eq!(
        doc.is_blank(),
        doc.image_tokens().is_empty() && spaces_only,
        "blank disagrees with the tokens and text of {value}"
    );
    assert!(
        doc.char_count() <= plain.chars().count(),
        "more characters than plain text in {value}"
    );
    true
}

/// 文字节点落在第 `depth` 层的文档：`doc` 是第 1 层，中间全是引用。
fn nested_rich_text(depth: usize) -> Value {
    let mut node = json!({"type": "paragraph", "content": [{"type": "text", "text": "x"}]});
    for _ in 3..depth {
        node = json!({"type": "blockquote", "content": [node]});
    }
    json!({"type": "doc", "content": [node]})
}

/// 每个种子以 `0` 开头选全部工具。超过解析器体积上限的样本比 libFuzzer 的输入上限还长，那条路径留给单元测试；
/// 这里的长文本取一条客户端消息装得下的量级。
fn rich_text_seeds() -> Vec<Vec<u8>> {
    let link = |href: &str| {
        json!({"type": "doc", "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": "x", "marks": [{"type": "link", "attrs": {"href": href}}]}
        ]}]})
    };
    let mut seeds = vec![
        include_str!("../../crates/livecell/src/sdui/rich_text/fixtures/all_tools.json").to_owned(),
        "null".to_owned(),
        r#"{"type":"doc","content":[{"type":"table"}]}"#.to_owned(),
        r#"{"type":"doc","content":[{"type":"heading","attrs":{"level":"2"}}]}"#.to_owned(),
    ];
    seeds.extend(
        [
            nested_rich_text(RichTextRules::MAX_DEPTH),
            nested_rich_text(RichTextRules::MAX_DEPTH + 1),
            link("javascript:alert(1)"),
            link("mailto:a@e.test"),
            json!({"type": "doc", "content": [{"type": "codeBlock", "content": [
                {"type": "text", "text": "<a>".repeat(20_000)}
            ]}]}),
        ]
        .map(|value| value.to_string()),
    );
    seeds
        .into_iter()
        .map(|json| format!("0{json}").into_bytes())
        .collect()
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
    let mut future = std::pin::pin!(records.load(&query));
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
        "- [x] done\n- [ ] open\n\n3. third\n\n| a | b |\n|:-|-:|\n| 1 | ~~2~~ |",
        "text[^1]\n\n[^1]: note\n\n> quote\n\n```rust\nfn main() {}\n```",
        "[x](javascript:alert(1)) <script>alert(1)</script> ![i](data:image/png,x)",
    ] {
        seeds.push(("sdui_markdown", text.as_bytes().to_vec()));
    }
    for html in [
        "<div><strong>a</strong><em>b</em><del>c</del><br></div><h1>t</h1><blockquote>q</blockquote><pre>p</pre><ul><li>1</li></ul><ol><li>2</li></ol>",
        "<a href=\"https://e.test/x\" target=\"_blank\">go</a><a href=\"mailto:a@e.test\">m</a><a href=\"/relative\">r</a>",
        "<script>alert(1)</script><img src=x onerror=alert(2)><a href=\"java&#x09;script:alert(3)\">x</a><div class=\"c\" onclick=\"alert(4)\">y</div><!-- c -->",
        "<a href=\"https://a\"><table><a href=\"https://b\">nested</a></table></a><svg><a href=\"javascript:1\">s</a></svg>",
    ] {
        seeds.push(("sdui_sanitize_html", html.as_bytes().to_vec()));
    }
    for seed in rich_text_seeds() {
        seeds.push(("sdui_rich_text", seed));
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

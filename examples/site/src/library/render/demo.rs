//! `rust demo=<主题>/<名字>` 代码块的实时交互沙盒框：顶部是实时状态顶栏与交互舞台，下方是可折叠展开的纯净后端实现源码。

use super::slug::escape;
use crate::layout::icons;

const OPEN: &str = "<!--site-demo:";
const CLOSE: &str = "-->";

/// 围栏信息串里的 `demo=<名字>`；没有这个词的代码块照常是普通代码块。
pub(super) fn fence_demo(info: &str) -> Option<String> {
    info.split([' ', ','])
        .find_map(|word| word.strip_prefix("demo="))
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// `code` 是已经着色的代码块 HTML。
pub(super) fn demo_box(name: &str, code: &str) -> String {
    let name = escape(name);
    format!(
        "<figure class=\"site-demo\" data-livecell-key=\"demo:{name}\"><div class=\"site-demo-bar\"><span class=\"site-demo-live\"><span class=\"site-demo-dot\" aria-hidden=\"true\"></span>实时交互沙盒</span><code class=\"site-demo-id\">{name}</code></div><div class=\"site-demo-stage\" role=\"group\" aria-label=\"实时示例\">{OPEN}{name}{CLOSE}</div><details class=\"site-demo-source\" open><summary class=\"site-demo-source-bar\"><span class=\"site-demo-source-title\"><span class=\"site-demo-source-chevron\" aria-hidden=\"true\">{chevron}</span>查看后端实现源码（Rust）</span><span class=\"site-demo-source-hint\">折叠 / 展开</span></summary>{code}</details></figure>",
        chevron = icons::chevron_down(),
    )
}

/// 正文里的一段：普通 HTML，或一个示例预览的位置。
pub enum Piece<'a> {
    Html(&'a str),
    Demo(String),
}

/// 按占位符把正文拆成普通 HTML 与示例预览，顺序不变。
pub fn pieces(html: &str) -> Vec<Piece<'_>> {
    let mut found = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find(OPEN) {
        let after = &rest[start + OPEN.len()..];
        let Some(end) = after.find(CLOSE) else { break };
        found.push(Piece::Html(&rest[..start]));
        found.push(Piece::Demo(after[..end].to_owned()));
        rest = &after[end + CLOSE.len()..];
    }
    found.push(Piece::Html(rest));
    found
}

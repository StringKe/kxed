//! 目录项。`href` 是百分号编码后的片段，无 JS 时浏览器按普通锚点跳转；原始 id 另写进 `data-kxed-anchor-target`，browser 扩展据此 `getElementById`，无需解码 URL。

use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::{Html, HtmlA, HtmlLi, HtmlUl, ToHtml};
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};

const FRAGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'<')
    .add(b'>')
    .add(b'`')
    .add(b'#')
    .add(b'%');

pub struct AnchorLink {
    id: Closure<String>,
    title: Closure<String>,
    children: Vec<AnchorLink>,
}

impl AnchorLink {
    /// `id` 是目标元素的 id，不带 `#`。
    pub fn new(id: impl IntoClosure<String>, title: impl IntoClosure<String>) -> Self {
        Self {
            id: id.into_closure(),
            title: title.into_closure(),
            children: Vec::new(),
        }
    }

    pub fn child(mut self, child: AnchorLink) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = AnchorLink>) -> Self {
        self.children.extend(children);
        self
    }

    fn render(&self, ctx: &ClosureCtx<'_>, level: &Level<'_>) -> Option<Html> {
        let id = self.id.get(ctx);
        if !valid_id(&id) {
            return None;
        }
        let mut link = HtmlA::new()
            .class("kxed-anchor-link")
            .href(fragment(&id))
            .data("kxed-anchor-target", id.as_str());
        if level.active == Some(id.as_str()) {
            link = link.aria("current", "location");
        }
        let mut item = HtmlLi::new()
            .class("kxed-anchor-item")
            .data("depth", level.depth.to_string())
            .attr("style", format!("--kxed-anchor-depth: {}", level.depth))
            .child(link.child(Html::text(&self.title.get(ctx))));
        if level.nested {
            let rows = render_links(&self.children, ctx, &level.deeper());
            if !rows.is_empty() {
                item = item.child(list(rows));
            }
        }
        Some(item.to_html())
    }
}

pub(super) struct Level<'a> {
    pub(super) depth: u16,
    pub(super) nested: bool,
    pub(super) active: Option<&'a str>,
}

impl Level<'_> {
    fn deeper(&self) -> Self {
        Level {
            depth: self.depth.saturating_add(1),
            nested: self.nested,
            active: self.active,
        }
    }
}

/// id 不合法的项连同子项整体不渲染：指向不存在片段的链接对读者没有用处。
pub(super) fn render_links(
    links: &[AnchorLink],
    ctx: &ClosureCtx<'_>,
    level: &Level<'_>,
) -> Vec<Html> {
    links
        .iter()
        .filter_map(|link| link.render(ctx, level))
        .collect()
}

pub(super) fn list(rows: Vec<Html>) -> Html {
    // `list-style: none` 会让 Safari 丢掉列表语义，显式 role 把它补回来。
    HtmlUl::new()
        .class("kxed-anchor-list")
        .role("list")
        .children(rows)
        .to_html()
}

/// HTML 规范要求 id 非空且不含 ASCII 空白；控制字符同样无法作为可读片段。
pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && !id
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}

fn fragment(id: &str) -> String {
    format!("#{}", utf8_percent_encode(id, FRAGMENT))
}

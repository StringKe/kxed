//! 目录项。`href` 是百分号编码后的片段，无 JS 时浏览器按普通锚点跳转；原始 id 另写进 `data-kxed-anchor-target`，browser 扩展据此 `getElementById`，无需解码 URL。

use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::{write_el, AttrBag, AttrBagExt, RenderSink};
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

    fn render(&self, ctx: &ClosureCtx<'_>, level: &Level<'_>, sink: &mut RenderSink<'_>) {
        let id = self.id.get(ctx);
        if !valid_id(&id) {
            return;
        }
        let mut link_attrs = AttrBag::new()
            .class("kxed-anchor-link")
            .attr("href", fragment(&id))
            .data("kxed-anchor-target", id.as_str());
        if level.active == Some(id.as_str()) {
            link_attrs = link_attrs.aria("current", "location");
        }
        let title = self.title.get(ctx);
        let item_attrs = AttrBag::new()
            .class("kxed-anchor-item")
            .data("depth", level.depth.to_string())
            .attr("style", format!("--kxed-anchor-depth: {}", level.depth));
        write_el(sink, "li", &item_attrs, |s| {
            write_el(s, "a", &link_attrs, |s2| {
                s2.buf.push_escaped(&title);
            });
            if level.nested && has_valid_links(&self.children, ctx) {
                render_list(&self.children, ctx, &level.deeper(), s);
            }
        });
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

pub(super) fn has_valid_links(links: &[AnchorLink], ctx: &ClosureCtx<'_>) -> bool {
    links.iter().any(|link| valid_id(&link.id.get(ctx)))
}

/// id 不合法的项连同子项整体不渲染：指向不存在片段的链接对读者没有用处。
pub(super) fn render_list(
    links: &[AnchorLink],
    ctx: &ClosureCtx<'_>,
    level: &Level<'_>,
    sink: &mut RenderSink<'_>,
) {
    // `list-style: none` 会让 Safari 丢掉列表语义，显式 role 把它补回来。
    let attrs = AttrBag::new().class("kxed-anchor-list").role("list");
    write_el(sink, "ul", &attrs, |s| {
        for link in links {
            link.render(ctx, level, s);
        }
    });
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

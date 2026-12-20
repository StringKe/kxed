//! 文档转 HTML。标签与属性是固定的一小组，文字与属性值全部转义。
//! 只有最外层的块带 `dir="auto"`，浏览器按整块第一个强方向字符定方向，列表符号、缩进与引用竖线跟着走；里层的块不写，从最外层块继承，写了反而会让外层算不出方向。

use super::node::{Block, Inline, LinkRef, Marks};
use super::RichTextDoc;
use crate::sdui::url::is_safe_href;
use crate::{escape_attr_into, escape_text_into};
use std::fmt::Write as _;

type Resolve<'a> = &'a dyn Fn(&str) -> Option<String>;

impl RichTextDoc {
    /// 转 HTML。产物只含固定的一组标签与属性，文字与属性值全部转义，不输出 HTML 的 `target` 属性。
    /// 解析函数返回 `None`，或返回的地址过不了 `is_safe_href`：图片整个省略，链接只输出文字。
    pub fn to_html(
        &self,
        image_url: &dyn Fn(&str) -> Option<String>,
        target_url: &dyn Fn(&str) -> Option<String>,
    ) -> String {
        let mut writer = Writer {
            html: String::new(),
            image_url,
            target_url,
        };
        writer.blocks(&self.blocks, " dir=\"auto\"");
        writer.html
    }
}

struct Writer<'a> {
    html: String,
    image_url: Resolve<'a>,
    target_url: Resolve<'a>,
}

impl Writer<'_> {
    /// `dir` 是写在这一层块上的属性文本：最外层是 ` dir="auto"`，里层是空串。
    fn blocks(&mut self, blocks: &[Block], dir: &str) {
        for block in blocks {
            match block {
                Block::Paragraph(content) => self.inlines("p", dir, content),
                Block::Heading { level: 2, content } => self.inlines("h2", dir, content),
                Block::Heading { content, .. } => self.inlines("h3", dir, content),
                Block::Blockquote(content) => {
                    let _ = write!(self.html, "<blockquote{dir}>");
                    self.blocks(content, "");
                    self.html.push_str("</blockquote>");
                }
                Block::Code(text) => {
                    self.html.push_str("<pre dir=\"ltr\"><code>");
                    escape_text_into(&mut self.html, text);
                    self.html.push_str("</code></pre>");
                }
                Block::BulletList(items) => {
                    let _ = write!(self.html, "<ul{dir}>");
                    self.items(items);
                    self.html.push_str("</ul>");
                }
                Block::OrderedList { start, items } => {
                    let _ = write!(self.html, "<ol{dir}");
                    if *start != 1 {
                        let _ = write!(self.html, " start=\"{start}\"");
                    }
                    self.html.push('>');
                    self.items(items);
                    self.html.push_str("</ol>");
                }
                Block::Image {
                    token,
                    alt,
                    width,
                    height,
                } => self.image(token, alt, *width, *height),
            }
        }
    }

    fn items(&mut self, items: &[Vec<Block>]) {
        for item in items {
            self.html.push_str("<li>");
            self.blocks(item, "");
            self.html.push_str("</li>");
        }
    }

    fn inlines(&mut self, tag: &str, dir: &str, content: &[Inline]) {
        let _ = write!(self.html, "<{tag}{dir}>");
        for inline in content {
            match inline {
                Inline::Text { text, marks } => self.text(text, marks),
                Inline::HardBreak => self.html.push_str("<br>"),
            }
        }
        let _ = write!(self.html, "</{tag}>");
    }

    /// 标记的嵌套顺序固定为 `a > strong > em > s`，同一份文档每次得到同一段 HTML。
    fn text(&mut self, text: &str, marks: &Marks) {
        let href = marks.link.as_ref().and_then(|link| match link {
            LinkRef::Href(href) => Some(href.clone()),
            LinkRef::Target(target) => (self.target_url)(target).filter(|href| is_safe_href(href)),
        });
        let tags = [
            (marks.bold, "strong"),
            (marks.italic, "em"),
            (marks.strike, "s"),
        ];
        if let Some(href) = &href {
            self.html.push_str("<a href=\"");
            escape_attr_into(&mut self.html, href);
            self.html
                .push_str("\" rel=\"noopener noreferrer nofollow\">");
        }
        for (_, tag) in tags.iter().filter(|(on, _)| *on) {
            let _ = write!(self.html, "<{tag}>");
        }
        escape_text_into(&mut self.html, text);
        for (_, tag) in tags.iter().rev().filter(|(on, _)| *on) {
            let _ = write!(self.html, "</{tag}>");
        }
        if href.is_some() {
            self.html.push_str("</a>");
        }
    }

    fn image(&mut self, token: &str, alt: &str, width: u16, height: u16) {
        let Some(src) = (self.image_url)(token).filter(|src| is_safe_href(src)) else {
            return;
        };
        self.html.push_str("<img src=\"");
        escape_attr_into(&mut self.html, &src);
        self.html.push_str("\" alt=\"");
        escape_attr_into(&mut self.html, alt);
        let _ = write!(
            self.html,
            "\" width=\"{width}\" height=\"{height}\" loading=\"lazy\" decoding=\"async\">"
        );
    }
}

//! 文档转 HTML。标签与属性是固定的一小组，文字与属性值全部转义。
//! 只有最外层的块带 `dir="auto"`，浏览器按整块第一个强方向字符定方向，列表符号、缩进与引用竖线跟着走；里层的块不写，从最外层块继承，写了反而会让外层算不出方向。

use super::node::{Block, Cell, Inline, Layout, LinkRef, Marks};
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
                Block::Paragraph { layout, content } => self.inlines("p", dir, *layout, content),
                Block::Heading {
                    level,
                    layout,
                    content,
                } => {
                    let tag = if *level == 2 { "h2" } else { "h3" };
                    self.inlines(tag, dir, *layout, content);
                }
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
                Block::Table(rows) => self.table(rows, dir),
            }
        }
    }

    /// 外层的 `div` 是横向滚动的框，列多时表格在框里滚，不撑宽页面。
    fn table(&mut self, rows: &[Vec<Cell>], dir: &str) {
        let _ = write!(self.html, "<div data-kxed-table{dir}><table><tbody>");
        for row in rows {
            self.html.push_str("<tr>");
            for cell in row {
                let tag = if cell.header { "th" } else { "td" };
                let _ = write!(self.html, "<{tag}>");
                self.blocks(&cell.content, "");
                let _ = write!(self.html, "</{tag}>");
            }
            self.html.push_str("</tr>");
        }
        self.html.push_str("</tbody></table></div>");
    }

    /// 档位名写进 `data-kxed-*`，颜色、字号与行距的取值都在 `richtext-body.css`。对齐不用 `data-kxed-align`：那是浮层定位的属性，局部刷新不更新它。
    fn preset(&mut self, name: &str, value: Option<&str>) {
        if let Some(value) = value {
            let _ = write!(self.html, " data-kxed-{name}=\"{value}\"");
        }
    }

    fn items(&mut self, items: &[Vec<Block>]) {
        for item in items {
            self.html.push_str("<li>");
            self.blocks(item, "");
            self.html.push_str("</li>");
        }
    }

    fn inlines(&mut self, tag: &str, dir: &str, layout: Layout, content: &[Inline]) {
        let _ = write!(self.html, "<{tag}{dir}");
        self.preset("text-align", layout.align);
        self.preset("line-height", layout.line_height);
        self.html.push('>');
        for inline in content {
            match inline {
                Inline::Text { text, marks } => self.text(text, marks),
                Inline::HardBreak => self.html.push_str("<br>"),
            }
        }
        let _ = write!(self.html, "</{tag}>");
    }

    /// 标记的嵌套顺序固定为 `a > span > strong > em > u > s`，同一份文档每次得到同一段 HTML。
    /// 样式在链接里层，选了颜色的链接文字才显示所选的颜色。
    fn text(&mut self, text: &str, marks: &Marks) {
        let href = marks.link.as_ref().and_then(|link| match link {
            LinkRef::Href(href) => Some(href.clone()),
            LinkRef::Target(target) => (self.target_url)(target).filter(|href| is_safe_href(href)),
        });
        let tags = [
            (marks.bold, "strong"),
            (marks.italic, "em"),
            (marks.underline, "u"),
            (marks.strike, "s"),
        ];
        if let Some(href) = &href {
            self.html.push_str("<a href=\"");
            escape_attr_into(&mut self.html, href);
            self.html
                .push_str("\" rel=\"noopener noreferrer nofollow\">");
        }
        if let Some(style) = marks.style {
            self.html.push_str("<span");
            self.preset("text-color", style.color);
            self.preset("text-background", style.background);
            self.preset("text-size", style.size);
            self.html.push('>');
        }
        for (_, tag) in tags.iter().filter(|(on, _)| *on) {
            let _ = write!(self.html, "<{tag}>");
        }
        escape_text_into(&mut self.html, text);
        for (_, tag) in tags.iter().rev().filter(|(on, _)| *on) {
            let _ = write!(self.html, "</{tag}>");
        }
        if marks.style.is_some() {
            self.html.push_str("</span>");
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

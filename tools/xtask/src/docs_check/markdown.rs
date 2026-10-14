//! 各条文档规则共用的 Markdown 结构：标题、代码块、行内代码与表格，都带 1 起的行号。

use super::links::html_ids;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

pub struct Heading {
    pub line: usize,
    pub level: usize,
    pub text: String,
}

pub struct Fence {
    pub line: usize,
    pub info: String,
    pub body: String,
}

#[derive(Default)]
pub struct Cell {
    pub text: String,
    pub code: Vec<String>,
    /// 单元格里链接的原始目标，按出现顺序。
    pub links: Vec<String>,
    /// 单元格里行内 HTML 声明的 `id` 与 `name`。
    pub ids: Vec<String>,
}

pub struct Row {
    pub line: usize,
    pub cells: Vec<Cell>,
}

pub struct Table {
    /// 表格之前最近一个标题的文字。
    pub section: String,
    pub head: Vec<Cell>,
    pub rows: Vec<Row>,
}

#[derive(Default)]
pub struct Outline {
    pub headings: Vec<Heading>,
    pub fences: Vec<Fence>,
    pub inline_code: Vec<(usize, String)>,
    pub tables: Vec<Table>,
}

pub fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
}

pub fn line_of(source: &str, offset: usize) -> usize {
    source[..offset].matches('\n').count() + 1
}

pub fn outline(source: &str) -> Outline {
    let mut outline = Outline::default();
    let mut heading: Option<Heading> = None;
    let mut fence: Option<Fence> = None;
    let mut table: Option<Table> = None;
    let mut in_head = false;
    let mut cell: Option<Cell> = None;
    for (event, range) in Parser::new_ext(source, options()).into_offset_iter() {
        let line = line_of(source, range.start);
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                heading = Some(Heading {
                    line,
                    level: level as usize,
                    text: String::new(),
                });
            }
            Event::End(TagEnd::Heading(_)) => outline.headings.extend(heading.take()),
            Event::Start(Tag::CodeBlock(kind)) => {
                let info = match kind {
                    CodeBlockKind::Fenced(info) => info.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                fence = Some(Fence {
                    line,
                    info,
                    body: String::new(),
                });
            }
            Event::End(TagEnd::CodeBlock) => outline.fences.extend(fence.take()),
            Event::Start(Tag::Table(_)) => {
                let section = outline
                    .headings
                    .last()
                    .map(|heading| heading.text.clone())
                    .unwrap_or_default();
                table = Some(Table {
                    section,
                    head: Vec::new(),
                    rows: Vec::new(),
                });
            }
            Event::End(TagEnd::Table) => outline.tables.extend(table.take()),
            Event::Start(Tag::TableHead) => in_head = true,
            Event::End(TagEnd::TableHead) => in_head = false,
            Event::Start(Tag::TableRow) => {
                if let Some(table) = table.as_mut() {
                    table.rows.push(Row {
                        line,
                        cells: Vec::new(),
                    });
                }
            }
            Event::Start(Tag::TableCell) => cell = Some(Cell::default()),
            Event::End(TagEnd::TableCell) => {
                if let (Some(table), Some(cell)) = (table.as_mut(), cell.take()) {
                    match table.rows.last_mut() {
                        Some(row) if !in_head => row.cells.push(cell),
                        _ => table.head.push(cell),
                    }
                }
            }
            Event::Text(text) => {
                if let Some(fence) = fence.as_mut() {
                    fence.body.push_str(&text);
                }
                push_text(&mut heading, &mut cell, &text);
            }
            Event::Code(code) => {
                outline.inline_code.push((line, code.to_string()));
                push_text(&mut heading, &mut cell, &code);
                if let Some(cell) = cell.as_mut() {
                    cell.code.push(code.to_string());
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                if let Some(cell) = cell.as_mut() {
                    cell.links.push(dest_url.to_string());
                }
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                if let Some(cell) = cell.as_mut() {
                    cell.ids.extend(html_ids(&html));
                }
            }
            _ => {}
        }
    }
    outline
}

fn push_text(heading: &mut Option<Heading>, cell: &mut Option<Cell>, text: &str) {
    if let Some(heading) = heading.as_mut() {
        heading.text.push_str(text);
    }
    if let Some(cell) = cell.as_mut() {
        cell.text.push_str(text);
    }
}

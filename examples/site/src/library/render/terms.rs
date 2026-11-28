//! 术语表的词条：首列表头是「术语」的表格，每个正文行是一个词条。词条在首列里放一个锚点，搜索结果与链接能直接落到这一行。

use super::slug::Slugger;
use pulldown_cmark::{Event, Tag, TagEnd};

pub struct Term {
    pub id: String,
    pub name: String,
    pub definition: String,
}

/// 逐个事件跟踪表格：表头的首列是「术语」时，往后的每一行收成词条，并在首列单元格里插入锚点。
#[derive(Default)]
pub struct TermTable {
    is_terms: bool,
    row: Vec<String>,
    cell: String,
    cell_at: usize,
    id: String,
}

impl TermTable {
    /// 在 `event` 追加到 `events` 之前调用。
    pub fn track<'a>(
        &mut self,
        event: &Event<'a>,
        events: &mut Vec<Event<'a>>,
        slugs: &mut Slugger,
        terms: &mut Vec<Term>,
    ) {
        match event {
            Event::Start(Tag::Table(_)) => *self = Self::default(),
            Event::Start(Tag::TableRow) => {
                self.row.clear();
                self.id.clear();
            }
            Event::Start(Tag::TableCell) => {
                self.cell.clear();
                self.cell_at = events.len() + 1;
            }
            Event::Text(text) | Event::Code(text) => self.cell.push_str(text),
            Event::End(TagEnd::TableCell) => {
                let name = self.cell.trim().to_owned();
                if self.is_terms && self.row.is_empty() && !name.is_empty() {
                    self.id = slugs.anchor(&format!("term-{name}"));
                    events.insert(
                        self.cell_at,
                        Event::InlineHtml(
                            format!("<a id=\"{}\" class=\"site-term-anchor\"></a>", self.id).into(),
                        ),
                    );
                }
                self.row.push(name);
            }
            Event::End(TagEnd::TableHead) => {
                self.is_terms = self.row.first().is_some_and(|first| first == "术语");
                self.row.clear();
            }
            Event::End(TagEnd::TableRow) if self.is_terms && !self.id.is_empty() => {
                if let [name, definition, ..] = self.row.as_slice() {
                    terms.push(Term {
                        id: self.id.clone(),
                        name: name.clone(),
                        definition: definition.clone(),
                    });
                }
            }
            _ => {}
        }
    }
}

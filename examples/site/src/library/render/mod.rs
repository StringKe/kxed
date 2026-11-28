//! 文档 Markdown 到 HTML。源文本来自本仓库，是可信输入：原始 HTML（`<details>`、`<img>`）原样保留。
//! 标题按 GitHub 的规则生成 id，支持 GFM 语义提示框（`> [!NOTE]` 等）；过长文档按二级标题拆成子页。

mod alerts;
mod code;
mod demo;
mod highlight;
mod slug;
mod terms;
mod types;

use code::Fence;
pub use code::{code_block, diagram};
pub use demo::{pieces, Piece};
pub use slug::{escape, PartNames};
pub use types::{Chunk, DemoBlock, Part, Rendered, Term, TocEntry};

use super::links::Linker;
use pulldown_cmark::{CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use slug::{part_slug, raw_ids, Slugger};
use std::collections::HashSet;
use terms::TermTable;
use types::{Open, PartHead, PendingHeading};

/// 超过这么多字节的 Markdown 才拆成子页：最长的合同文档整页可达数万像素。
pub const SPLIT_BYTES: usize = 80_000;

/// `names` 是这篇文档登记过地址短名的子页，没登记的子页按标题自动取名。
pub fn render(
    path: &str,
    route: &str,
    source: &str,
    linker: &Linker<'_>,
    names: &PartNames,
) -> Rendered {
    let split = source.len() > SPLIT_BYTES;
    let rendered = render_with(path, route, source, linker, names, split);
    if split && rendered.parts.len() < 2 {
        return render_with(path, route, source, linker, names, false);
    }
    rendered
}

fn render_with(
    path: &str,
    route: &str,
    source: &str,
    linker: &Linker<'_>,
    names: &PartNames,
    split: bool,
) -> Rendered {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM;
    let mut state = State {
        path,
        route,
        linker,
        names,
        taken: HashSet::new(),
        split,
        slugs: Slugger::default(),
        title: None,
        finished: Vec::new(),
        current: Open::default(),
        heading: None,
        code: None,
        blocks: 0,
        raw: 0,
        table: TermTable::default(),
    };
    for event in Parser::new_ext(source, options) {
        state.push(event);
    }
    state.finish()
}

struct State<'s, 'l> {
    path: &'s str,
    route: &'s str,
    linker: &'s Linker<'l>,
    names: &'s PartNames,
    taken: HashSet<String>,
    split: bool,
    slugs: Slugger,
    title: Option<String>,
    finished: Vec<(Option<PartHead>, Chunk)>,
    current: Open<'s>,
    heading: Option<PendingHeading<'s>>,
    code: Option<Fence>,
    blocks: usize,
    raw: usize,
    table: TermTable,
}

impl<'s> State<'s, '_> {
    fn push(&mut self, event: Event<'s>) {
        let event = self.rewrite(event);
        if self.code.is_some() {
            self.collect_code(event);
            return;
        }
        match event {
            Event::Start(Tag::CodeBlock(kind)) => self.code = Some(Fence::open(&kind)),
            Event::Start(Tag::Heading { level, .. }) => {
                let starts_part =
                    self.split && level == HeadingLevel::H2 && self.blocks == 0 && self.raw == 0;
                if starts_part {
                    let previous = std::mem::take(&mut self.current);
                    self.finished.push(previous.seal());
                }
                self.heading = Some(PendingHeading {
                    level,
                    starts_part,
                    events: Vec::new(),
                    text: String::new(),
                });
            }
            Event::End(TagEnd::Heading(_)) => self.finish_heading(),
            other => self.plain(other),
        }
    }

    fn plain(&mut self, event: Event<'s>) {
        self.track(&event);
        if self.heading.is_none() {
            let before = self.current.chunk.terms.len();
            self.table.track(
                &event,
                &mut self.current.events,
                &mut self.slugs,
                &mut self.current.chunk.terms,
            );
            if let Some(term) = self.current.chunk.terms.get(before) {
                self.current.chunk.ids.push(term.id.clone());
            }
        }
        if let Event::Text(text) | Event::Code(text) = &event {
            match self.heading.as_mut() {
                Some(heading) => heading.text.push_str(text),
                None => self.current.chunk.text.push_str(text),
            }
        }
        match &event {
            Event::SoftBreak | Event::HardBreak | Event::End(TagEnd::TableCell) => {
                self.current.chunk.text.push(' ');
            }
            Event::End(
                TagEnd::Paragraph | TagEnd::Item | TagEnd::TableRow | TagEnd::BlockQuote(_),
            ) => self.current.chunk.text.push('\n'),
            _ => {}
        }
        match self.heading.as_mut() {
            Some(heading) => heading.events.push(event),
            None => match event {
                Event::Start(Tag::BlockQuote(Some(kind))) => {
                    self.current
                        .events
                        .push(Event::Html(alerts::open(kind).into()));
                }
                Event::End(TagEnd::BlockQuote(Some(_))) => {
                    self.current.events.push(Event::Html(alerts::CLOSE.into()));
                }
                Event::Start(Tag::Table(_)) => {
                    self.current
                        .events
                        .push(Event::Html("<div class=\"site-table\">".into()));
                    self.current.events.push(event);
                }
                Event::End(TagEnd::Table) => {
                    self.current.events.push(event);
                    self.current.events.push(Event::Html("</div>".into()));
                }
                other => self.current.events.push(other),
            },
        }
    }

    fn track(&mut self, event: &Event<'s>) {
        match event {
            Event::Start(
                Tag::BlockQuote(_)
                | Tag::List(_)
                | Tag::Item
                | Tag::FootnoteDefinition(_)
                | Tag::Table(_),
            ) => self.blocks += 1,
            Event::End(
                TagEnd::BlockQuote(_)
                | TagEnd::List(_)
                | TagEnd::Item
                | TagEnd::FootnoteDefinition
                | TagEnd::Table,
            ) => self.blocks = self.blocks.saturating_sub(1),
            Event::Html(html) | Event::InlineHtml(html) => {
                self.current.chunk.ids.extend(raw_ids(html));
                self.raw += html.matches("<details").count();
                self.raw = self.raw.saturating_sub(html.matches("</details>").count());
            }
            _ => {}
        }
    }

    fn collect_code(&mut self, event: Event<'s>) {
        let Some(fence) = self.code.as_mut() else {
            return;
        };
        match event {
            Event::Text(text) => fence.body.push_str(&text),
            Event::End(TagEnd::CodeBlock) => {
                let fence = self.code.take().unwrap_or_default();
                let block = fence.close(&mut self.current.chunk.demos);
                self.current.events.push(Event::Html(block.into()));
            }
            _ => {}
        }
    }

    fn finish_heading(&mut self) {
        let Some(heading) = self.heading.take() else {
            return;
        };
        let text = heading.text.trim().to_owned();
        let id = self.slugs.anchor(&text);
        let source = heading.level as u8;
        let level = match source {
            _ if heading.starts_part => 1,
            3.. if self.split => source - 1,
            _ => source,
        };
        if heading.starts_part {
            let slug = part_slug(&text, &id, self.names, &mut self.taken);
            self.current.part = Some(PartHead {
                id: id.clone(),
                slug,
                title: text.clone(),
            });
        } else if source == 1 && self.title.is_none() {
            self.title = Some(text.clone());
        } else if (2..=3).contains(&level) {
            self.current.chunk.toc.push(TocEntry {
                level,
                id: id.clone(),
                text: text.clone(),
            });
        }
        self.current.chunk.ids.push(id.clone());
        self.current.events.push(Event::Start(Tag::Heading {
            level: heading_level(level),
            id: Some(id.clone().into()),
            classes: Vec::new(),
            attrs: Vec::new(),
        }));
        self.current.events.extend(heading.events);
        if level >= 2 {
            self.current.events.push(Event::InlineHtml(
                format!("<a class=\"site-heading-anchor\" href=\"#{id}\" aria-label=\"链接到本节：{text}\">#</a>", id = slug::escape(&id), text = slug::escape(&text)).into(),
            ));
        }
        self.current
            .events
            .push(Event::End(TagEnd::Heading(heading_level(level))));
    }

    fn current_route(&self) -> String {
        match &self.current.part {
            Some(part) => format!("{}/{}", self.route, part.slug),
            None => self.route.to_owned(),
        }
    }

    fn rewrite(&self, event: Event<'s>) -> Event<'s> {
        match event {
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => Event::Start(Tag::Link {
                link_type,
                dest_url: CowStr::from(self.linker.link(
                    self.path,
                    &self.current_route(),
                    &dest_url,
                )),
                title,
                id,
            }),
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            }) => Event::Start(Tag::Image {
                link_type,
                dest_url: CowStr::from(self.linker.image(self.path, &dest_url)),
                title,
                id,
            }),
            other => other,
        }
    }

    fn finish(mut self) -> Rendered {
        let last = std::mem::take(&mut self.current);
        self.finished.push(last.seal());
        let mut head = Chunk::default();
        let mut parts = Vec::new();
        for (part, chunk) in self.finished {
            match part {
                Some(head) => parts.push(Part {
                    id: head.id,
                    slug: head.slug,
                    title: head.title,
                    chunk,
                }),
                None => head = chunk,
            }
        }
        Rendered {
            title: self.title,
            head,
            parts,
        }
    }
}

fn heading_level(level: u8) -> HeadingLevel {
    match level {
        1 => HeadingLevel::H1,
        2 => HeadingLevel::H2,
        3 => HeadingLevel::H3,
        4 => HeadingLevel::H4,
        5 => HeadingLevel::H5,
        _ => HeadingLevel::H6,
    }
}

#[cfg(test)]
mod tests;

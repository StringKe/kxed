//! 内存全文搜索：先列对象和快捷词的精确结果，再按标题、术语词条、小节与正文命中排序。
//! 其后按大区顺序（教程、概念在前，参考、架构在后）排列小节标题整词命中项与正文命中项（取完整命中句作摘要），同大区内词频高者靠前。

mod discovery;
mod snippet;

pub use discovery::SiteSearch;
pub use snippet::{fold, lead};

use super::{Doc, Library};
use crate::catalog::{Catalog, Example};
use kxed::plugins::livecell::sdui::SearchResult;
use snippet::{best, excerpt, gist};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

/// 一页最多列出的小节数，避免一个长文档占满结果面板。
const SECTIONS_PER_DOC: usize = 3;
/// 一篇文档的各个子页最多有几页以正文命中的身份出现在结果里。
const BODY_PAGES_PER_DOC: usize = 3;
/// 正文里词出现次数按这个数封顶，再多也不更相关。
const COUNT_CAP: usize = 10;

impl Library {
    pub fn search(&self, term: &str, limit: usize) -> Vec<SearchResult> {
        self.search_with_catalog(term, limit, None)
    }

    fn search_with_catalog(
        &self,
        term: &str,
        limit: usize,
        catalog: Option<&Catalog>,
    ) -> Vec<SearchResult> {
        let query = fold(term.trim());
        let words: Vec<String> = query.split_whitespace().map(str::to_owned).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<Hit> = self
            .docs
            .iter()
            .enumerate()
            .flat_map(|(index, doc)| {
                let example = catalog
                    .filter(|_| doc.section.is_none())
                    .and_then(|catalog| catalog.get(&doc.title));
                term_hit(index, doc, &words)
                    .into_iter()
                    .chain(hit(index, doc, &words, example))
            })
            .collect();
        hits.sort_by_key(Hit::order);
        // 一篇长文档的各个子页都含这个词时，正文命中只留前几页，免得一篇占满结果。
        let mut by_document: HashMap<&str, usize> = HashMap::new();
        // 多页包含同一引导短句时，命中词所在的短句相同就只列最靠前的一页。
        let mut sentences: HashSet<String> = HashSet::new();
        let ranked = hits
            .into_iter()
            .filter(|hit| {
                if hit.rank < BODY {
                    return true;
                }
                let count = by_document.entry(hit.path).or_default();
                *count += 1;
                *count <= BODY_PAGES_PER_DOC
                    && hit.results.iter().all(|result| {
                        sentences
                            .insert(gist(result.description_text().unwrap_or_default(), &words))
                    })
            })
            .flat_map(|hit| hit.results);
        let mut seen = HashSet::new();
        discovery::direct(self, query.trim_matches('`'))
            .into_iter()
            .chain(ranked)
            .filter(|result| seen.insert(result.url().to_owned()))
            .take(limit)
            .collect()
    }
}

/// 一页的命中：`rank` 是术语词条、标题、小节标题、正文；`tier` 在同一档里区分整题相同、题首相同与只是包含；
/// `section` 是页面所在大区的序号（示例排在最后），`count` 是词在正文里出现的次数。
struct Hit<'a> {
    rank: u8,
    tier: u8,
    section: usize,
    count: usize,
    index: usize,
    path: &'a str,
    results: Vec<SearchResult>,
}

const TERM: u8 = 0;
const TITLE: u8 = 1;
const SECTION: u8 = 2;
const BODY: u8 = 3;

impl Hit<'_> {
    /// 标题与搜索词整句相同的页排在一切之前（含术语词条），搜「WebSocket」先看到叫这个名字的教程。
    fn order(&self) -> (u8, u8, u8, usize, Reverse<usize>, usize) {
        let exact_title = self.rank == TITLE && self.tier == 0;
        (
            u8::from(!exact_title),
            self.rank,
            self.tier,
            self.section,
            Reverse(self.count),
            self.index,
        )
    }
}

/// 术语表词条：名字里整词包含每个搜索词。整名相同的排前面，结果直接链到词条所在的行。
fn term_hit<'a>(index: usize, doc: &'a Doc, words: &[String]) -> Option<Hit<'a>> {
    let joined = words.join(" ");
    let mut matched: Vec<(u8, SearchResult)> = doc
        .terms
        .iter()
        .filter_map(|term| {
            let name = fold(&term.name);
            if !words
                .iter()
                .all(|word| whole_word(&name, word) || whole_word(&name, bare_token(word)))
            {
                return None;
            }
            let tier = u8::from(name != joined);
            let result = SearchResult::new(&term.name, format!("{}#{}", doc.route, term.id))
                .group(doc.trail.clone())
                .description(excerpt(&term.definition));
            Some((tier, result))
        })
        .collect();
    matched.sort_by_key(|(tier, _)| *tier);
    matched.truncate(SECTIONS_PER_DOC);
    let tier = matched.first()?.0;
    Some(Hit {
        rank: TERM,
        tier,
        section: doc.section.unwrap_or(usize::MAX),
        count: 0,
        index,
        path: &doc.path,
        results: matched.into_iter().map(|(_, result)| result).collect(),
    })
}

fn hit<'a>(
    index: usize,
    doc: &'a Doc,
    words: &[String],
    example: Option<&Example>,
) -> Option<Hit<'a>> {
    let label = example.map(|example| fold(&example.title));
    let mut heading = fold(&doc.heading_text());
    if let Some(label) = &label {
        heading.push(' ');
        heading.push_str(label);
    }
    let appears = |word: &str| {
        heading.contains(word) || doc.headings.contains(word) || doc.lower.contains(word)
    };
    if !words
        .iter()
        .all(|word| appears(word) || appears(bare_token(word)))
    {
        return None;
    }
    let count = words
        .iter()
        .map(|word| {
            let direct = doc.lower.matches(word.as_str()).count();
            if direct > 0 {
                direct
            } else {
                doc.lower.matches(bare_token(word)).count()
            }
        })
        .sum::<usize>()
        .min(COUNT_CAP);
    let make = |rank: u8, tier: u8, results: Vec<SearchResult>| {
        Some(Hit {
            rank,
            tier,
            section: doc.section.unwrap_or(usize::MAX),
            count,
            index,
            path: &doc.path,
            results,
        })
    };
    let group = example.map(|example| format!("示例 · {}", example.category));
    let visible_title =
        || example.map_or_else(|| doc.display_title(), |example| example.title.clone());
    let entry = |url: String, title: &str| {
        SearchResult::new(title, url).group(group.as_deref().unwrap_or(&doc.trail))
    };
    let (strong, weak) = section_hits(doc, words, &entry);
    let own = fold(&doc.title);
    let names = [Some(own.as_str()), label.as_deref()];
    // 子页的标题命中要求小节自己的名字里有整词，只靠整篇文档名命中的子页不算，否则搜文档名会列出它的每一页。
    let title_hit = words
        .iter()
        .all(|word| heading.contains(word.as_str()) || heading.contains(bare_token(word)))
        && words.iter().any(|word| {
            names
                .into_iter()
                .flatten()
                .any(|name| whole_word(name, word) || whole_word(name, bare_token(word)))
        });
    if title_hit {
        let summary = example.map_or_else(
            || lead(&doc.text).unwrap_or_else(|| doc.doc_title.clone()),
            |example| example.summary.clone(),
        );
        let mut results = vec![entry(doc.route.clone(), &visible_title()).description(summary)];
        results.extend(strong);
        let bare_joined = words
            .iter()
            .map(|word| bare_token(word))
            .collect::<Vec<_>>()
            .join(" ");
        let joined = words.join(" ");
        let tier = if names
            .into_iter()
            .flatten()
            .any(|name| name == joined || name == bare_joined)
        {
            0
        } else if names.into_iter().flatten().any(|name| {
            name.starts_with(words[0].as_str()) || name.starts_with(bare_token(&words[0]))
        }) {
            1
        } else {
            2
        };
        return make(TITLE, tier, results);
    }
    if !strong.is_empty() {
        // 合同与设计文档的小节只在正文命中的档次里按大区排队，教程与概念里的正文命中排在它们前面。
        return make(if doc.contract { BODY } else { SECTION }, 0, strong);
    }
    // 术语表的正文就是词条行，命中别的词条的定义（「CronOwnership」「degraded」）只是噪音，词条命中已单独列出。
    if !doc.terms.is_empty() {
        return None;
    }
    let snippet = best(&doc.text, &doc.lower, words).or_else(|| {
        let stripped: Vec<String> = words
            .iter()
            .map(|word| bare_token(word).to_owned())
            .collect();
        (stripped != words)
            .then(|| best(&doc.text, &doc.lower, &stripped))
            .flatten()
    });
    match snippet {
        Some(sentence) => make(
            BODY,
            0,
            vec![entry(doc.route.clone(), &visible_title()).description(sentence)],
        ),
        // 词只在小节标题里作为词的一部分出现（owner 之于 ownership）：仍列出，但排在正文命中之后。
        None if !weak.is_empty() => make(BODY, 1, weak),
        None => None,
    }
}

/// 页内标题命中的小节，分成词整个出现的（`strong`）与只是词的一部分的（`weak`）；说明是「文档 > 上级小节」，让同名小节能分辨出在哪一篇。
fn section_hits(
    doc: &Doc,
    words: &[String],
    entry: &impl Fn(String, &str) -> SearchResult,
) -> (Vec<SearchResult>, Vec<SearchResult>) {
    let base = if doc.is_part() {
        format!("{} > {}", doc.doc_title, doc.title)
    } else {
        doc.title.clone()
    };
    let mut parent: Option<&str> = None;
    let (mut strong, mut weak) = (Vec::new(), Vec::new());
    for section in &doc.toc {
        if section.level <= 2 {
            parent = Some(&section.text);
        }
        let folded = fold(&section.text);
        if !words
            .iter()
            .any(|word| folded.contains(word.as_str()) || folded.contains(bare_token(word)))
        {
            continue;
        }
        let path = match parent {
            Some(parent) if section.level > 2 => format!("{base} > {parent}"),
            _ => base.clone(),
        };
        let result =
            entry(format!("{}#{}", doc.route, section.id), &section.text).description(path);
        if words
            .iter()
            .any(|word| whole_word(&folded, word) || whole_word(&folded, bare_token(word)))
        {
            strong.push(result);
        } else {
            weak.push(result);
        }
    }
    strong.truncate(SECTIONS_PER_DOC);
    weak.truncate(SECTIONS_PER_DOC);
    (strong, weak)
}

/// 剥去 `#[query]`、`query()`、`error_code!` 外围的宏与调用标点，使搜带标点的写法同样能命中词条与标题。
fn bare_token(word: &str) -> &str {
    let trimmed = word
        .strip_prefix("#[")
        .and_then(|rest| rest.strip_suffix(']'))
        .or_else(|| word.strip_prefix('#'))
        .unwrap_or(word)
        .trim_end_matches("()")
        .trim_end_matches('!');
    let is_ident = !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    if is_ident {
        trimmed
    } else {
        word
    }
}

/// 英文与数字词要整个词相等才算（owner 不是 ownership）；中文没有词界，含有即可，带标点的词（`Cargo.toml`）也按含有。
fn whole_word(text: &str, word: &str) -> bool {
    if word
        .chars()
        .all(|character| character.is_ascii_alphanumeric())
    {
        text.split(|character: char| !character.is_alphanumeric())
            .any(|token| token == word)
    } else {
        text.contains(word)
    }
}

#[cfg(test)]
mod tests;

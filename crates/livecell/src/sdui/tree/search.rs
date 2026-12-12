//! 服务端搜索过滤与高亮。命中节点与它的祖先保留，祖先在渲染时自动展开；命中节点之下的子树仍按用户自己的展开状态显示，因此可以从命中处继续往下看。只在已取回的节点里搜。

use super::index::TreeIndex;
use crate::sdui::{view, AssetCollector, ElementKind, HtmlBuffer, RenderSink, RenderSsr};
use std::collections::BTreeSet;

pub(crate) struct TreeFilter {
    query: Vec<char>,
    matches: BTreeSet<String>,
    ancestors: BTreeSet<String>,
}

impl TreeFilter {
    /// 搜索词去掉首尾空白后为空时不过滤。
    pub fn new(index: &TreeIndex, search: &str) -> Option<Self> {
        let query: Vec<char> = search.trim().chars().flat_map(char::to_lowercase).collect();
        if query.is_empty() {
            return None;
        }
        let matches: BTreeSet<String> = index
            .order()
            .iter()
            .filter(|id| {
                index
                    .label(id)
                    .is_some_and(|label| !ranges(label, &query).is_empty())
            })
            .cloned()
            .collect();
        let ancestors = matches.iter().flat_map(|id| index.ancestors(id)).collect();
        Some(Self {
            query,
            matches,
            ancestors,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.matches.is_empty()
    }

    /// 节点是否显示：命中、是命中节点的祖先，或者位于某个命中节点之下。
    pub fn shows(&self, id: &str, under_match: bool) -> bool {
        under_match || self.matches.contains(id) || self.ancestors.contains(id)
    }

    pub fn is_match(&self, id: &str) -> bool {
        self.matches.contains(id)
    }

    /// 祖先链上有命中时自动展开，不改动用户的展开集合。
    pub fn opens(&self, id: &str) -> bool {
        self.ancestors.contains(id)
    }

    /// 把命中片段包进 `<mark>`，其余按文本转义直写 `HtmlBuffer`。
    pub fn highlight(&self, label: &str, buf: &mut HtmlBuffer) {
        let spans = ranges(label, &self.query);
        if spans.is_empty() {
            buf.push_escaped(label);
            return;
        }
        let chars: Vec<char> = label.chars().collect();
        let mut cursor = 0;
        for (start, end) in spans {
            if start > cursor {
                let prefix: String = chars[cursor..start].iter().collect();
                buf.push_escaped(&prefix);
            }
            let hit: String = chars[start..end].iter().collect();
            let mark_class = ElementKind::TREE_MARK.default_classes();
            let mut assets = AssetCollector::new();
            let mut sink = RenderSink::new(buf, &mut assets);
            view! {
                <mark class={mark_class}>{&hit}</mark>
            }
            .render_to(&mut sink);
            cursor = end;
        }
        if cursor < chars.len() {
            let suffix: String = chars[cursor..].iter().collect();
            buf.push_escaped(&suffix);
        }
    }
}

/// 不区分大小写的非重叠命中区间，以 char 下标计。逐字符小写比较，多字节字符不会被切开；小写后变成多个字符的字母按展开后的序列比较，区间仍落在原字符边界上。
fn ranges(label: &str, query: &[char]) -> Vec<(usize, usize)> {
    let lowered: Vec<Vec<char>> = label
        .chars()
        .map(|character| character.to_lowercase().collect())
        .collect();
    let mut found = Vec::new();
    let mut start = 0;
    while start < lowered.len() {
        match match_at(&lowered[start..], query) {
            Some(length) => {
                found.push((start, start + length));
                start += length;
            }
            None => start += 1,
        }
    }
    found
}

fn match_at(lowered: &[Vec<char>], query: &[char]) -> Option<usize> {
    let mut consumed = 0;
    let mut offset = 0;
    while offset < query.len() {
        let folded = lowered.get(consumed)?;
        if query.get(offset..offset + folded.len())? != folded.as_slice() {
            return None;
        }
        offset += folded.len();
        consumed += 1;
    }
    Some(consumed)
}

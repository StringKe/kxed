//! 服务端搜索过滤与高亮。命中节点与它的祖先保留，祖先在渲染时自动展开；命中节点之下的子树仍按用户自己的展开状态显示，因此可以从命中处继续往下看。只在已取回的节点里搜。

use super::index::TreeIndex;
use crate::sdui::{AssetCollector, ElementKind, HtmlBuffer, RenderSink, RenderSsr, view};
use std::collections::HashSet;

pub(crate) struct TreeFilter {
    query: Vec<char>,
    matches: HashSet<String>,
    ancestors: HashSet<String>,
}

impl TreeFilter {
    /// 搜索词去掉首尾空白后为空时不过滤。
    pub fn new(index: &TreeIndex, search: &str) -> Option<Self> {
        let query: Vec<char> = search.trim().chars().flat_map(char::to_lowercase).collect();
        if query.is_empty() {
            return None;
        }
        let matches: HashSet<String> = index
            .order()
            .iter()
            .filter(|id| {
                index
                    .label(id)
                    .is_some_and(|label| ranges(label, &query).next().is_some())
            })
            .cloned()
            .collect();
        let mut ancestors = HashSet::new();
        for id in &matches {
            let mut current = index.parent(id);
            while let Some(parent) = current {
                if !ancestors.insert(parent.to_owned()) {
                    break;
                }
                current = index.parent(parent);
            }
        }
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
        let mut cursor = 0;
        for (start, end) in ranges(label, &self.query) {
            buf.push_escaped(&label[cursor..start]);
            let hit = &label[start..end];
            let mark_class = ElementKind::TREE_MARK.default_classes();
            let mut assets = AssetCollector::new();
            let mut sink = RenderSink::new(buf, &mut assets);
            view! {
                <mark class={mark_class}>{hit}</mark>
            }
            .render_to(&mut sink);
            cursor = end;
        }
        buf.push_escaped(&label[cursor..]);
    }
}

/// 只在原字符边界上开始和结束匹配。多字符小写映射须完整命中，返回非重叠的 UTF-8 字节区间。
fn ranges<'a>(label: &'a str, query: &'a [char]) -> impl Iterator<Item = (usize, usize)> + 'a {
    let mut chars = label.char_indices();
    std::iter::from_fn(move || {
        'search: loop {
            let mut probe = chars.clone();
            let (start, _) = chars.next()?;
            let mut remaining = query.iter();
            while let Some((at, ch)) = probe.next() {
                for lower in ch.to_lowercase() {
                    if remaining.next() != Some(&lower) {
                        continue 'search;
                    }
                }
                if remaining.len() == 0 {
                    chars = probe;
                    return Some((start, at + ch.len_utf8()));
                }
            }
            return None;
        }
    })
}

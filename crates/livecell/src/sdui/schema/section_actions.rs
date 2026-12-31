//! 页面按分节的 `key` 放进标题右侧的内容，例如详情页的记录动作。分节只认领，不知道里面是什么。

use super::{ClosureCtx, SchemaNode};
#[cfg(feature = "fly")]
use crate::sdui::{RenderSink, render_to_string, schema::nested::Collector};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

#[cfg_attr(not(feature = "fly"), allow(dead_code))]
#[derive(Default)]
pub(crate) struct SectionActions {
    by_key: BTreeMap<String, Vec<SchemaNode>>,
    found: Mutex<BTreeSet<String>>,
}

impl SectionActions {
    /// 渲染到这个分节时认领；同一次渲染里收集与输出各走一遍，所以认领不取走内容。
    pub(super) fn claim(&self, key: &str) -> &[SchemaNode] {
        let Some(nodes) = self.by_key.get(key) else {
            return &[];
        };
        let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        found.insert(key.to_owned());
        nodes
    }
}

#[cfg(feature = "fly")]
impl SectionActions {
    pub(crate) fn push(&mut self, key: &str, node: SchemaNode) {
        self.by_key.entry(key.to_owned()).or_default().push(node);
    }

    /// 丢弃输出再渲染一遍正文，条件隐藏的容器也往里走：没显示出来的分节借此认领，不会被当成 `key` 写错。
    pub(crate) fn probe(
        &self,
        ctx: &ClosureCtx<'_>,
        render: impl FnOnce(&ClosureCtx<'_>, &mut RenderSink<'_>),
    ) {
        let collector = Collector::default();
        let ctx = ctx.with_section_actions(Some(self));
        let ctx = ctx.collecting_all_into(&collector);
        let _ = render_to_string(|sink| render(&ctx, sink));
    }

    /// 渲染完正文仍没有分节认领的 `key` 与内容。
    pub(crate) fn unclaimed(&self) -> Vec<(&str, &[SchemaNode])> {
        let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        self.by_key
            .iter()
            .filter(|(key, _)| !found.contains(*key))
            .map(|(key, nodes)| (key.as_str(), nodes.as_slice()))
            .collect()
    }
}

impl<'a> ClosureCtx<'a> {
    /// 页面放给 `key` 这个分节的内容，没有时为空。
    pub(crate) fn section_actions(&self, key: &str) -> &'a [SchemaNode] {
        self.placed_actions()
            .map_or(&[], |actions| actions.claim(key))
    }
}

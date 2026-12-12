use super::{HookScope, RenderHookCtx, RenderHookSlot};
use crate::{RenderSink, RenderSsr, RenderSsrExt};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

pub type RenderHookFn = Arc<dyn Fn(&RenderHookCtx<'_>, &mut RenderSink<'_>) + Send + Sync>;
pub type RenderHookPredicate = Arc<dyn Fn(&RenderHookCtx<'_>) -> bool + Send + Sync>;

/// 异步预渲染钩子条目，与同步注册表按 `(weight, seq)` 归并输出。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreRenderedHook {
    pub slot: RenderHookSlot,
    pub weight: i32,
    pub seq: u64,
    pub html: String,
    pub assets: kxed_view::Assets,
}

impl PreRenderedHook {
    pub fn new(
        slot: impl Into<RenderHookSlot>,
        weight: i32,
        seq: u64,
        html: impl Into<String>,
    ) -> Self {
        Self {
            slot: slot.into(),
            weight,
            seq,
            html: html.into(),
            assets: kxed_view::Assets::new(),
        }
    }

    pub fn from_view(
        slot: impl Into<RenderHookSlot>,
        weight: i32,
        seq: u64,
        view: &impl RenderSsr,
    ) -> Self {
        let (html, assets) = view.render_with_assets();
        Self {
            slot: slot.into(),
            weight,
            seq,
            html,
            assets,
        }
    }

    pub fn with_assets(mut self, assets: kxed_view::Assets) -> Self {
        self.assets = assets;
        self
    }
}

/// 单条已注册同步渲染钩子，按 `(weight, seq)` 稳定排序。
#[derive(Clone)]
pub struct RenderHookEntry {
    pub id: Option<Cow<'static, str>>,
    pub slot: RenderHookSlot,
    pub scope: HookScope,
    pub weight: i32,
    pub seq: u64,
    pub predicate: Option<RenderHookPredicate>,
    pub render: RenderHookFn,
}

impl Debug for RenderHookEntry {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RenderHookEntry")
            .field("id", &self.id)
            .field("slot", &self.slot)
            .field("scope", &self.scope)
            .field("weight", &self.weight)
            .field("seq", &self.seq)
            .finish()
    }
}

/// 链式构建单条渲染钩子注册项。
pub struct RenderHookRegistration {
    slot: RenderHookSlot,
    scope: HookScope,
    weight: i32,
    id: Option<Cow<'static, str>>,
    predicate: Option<RenderHookPredicate>,
    render: RenderHookFn,
}

impl RenderHookRegistration {
    pub fn new<F>(slot: impl Into<RenderHookSlot>, f: F) -> Self
    where
        F: Fn(&RenderHookCtx<'_>, &mut RenderSink<'_>) + Send + Sync + 'static,
    {
        Self {
            slot: slot.into(),
            scope: HookScope::Global,
            weight: 0,
            id: None,
            predicate: None,
            render: Arc::new(f),
        }
    }

    pub fn view<F, V>(slot: impl Into<RenderHookSlot>, f: F) -> Self
    where
        F: Fn(&RenderHookCtx<'_>) -> V + Send + Sync + 'static,
        V: RenderSsr,
    {
        Self::new(slot, move |ctx, sink| {
            f(ctx).render_to(sink);
        })
    }

    pub fn scope(mut self, scope: HookScope) -> Self {
        self.scope = scope;
        self
    }

    pub fn weight(mut self, weight: i32) -> Self {
        self.weight = weight;
        self
    }

    pub fn id(mut self, id: impl Into<Cow<'static, str>>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn when<F>(mut self, predicate: F) -> Self
    where
        F: Fn(&RenderHookCtx<'_>) -> bool + Send + Sync + 'static,
    {
        self.predicate = Some(Arc::new(predicate));
        self
    }
}

/// 按槽位分桶并预排序的统一渲染钩子注册表。
#[derive(Clone, Default)]
pub struct RenderHookRegistry {
    buckets: HashMap<RenderHookSlot, Vec<RenderHookEntry>>,
    next_seq: u64,
    total_hooks: usize,
    document_hook_count: usize,
}

impl RenderHookRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.total_hooks == 0
    }

    pub fn len(&self) -> usize {
        self.total_hooks
    }

    pub fn add(&mut self, registration: RenderHookRegistration) -> &mut Self {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        let slot = registration.slot;
        if slot.is_document() {
            self.document_hook_count += 1;
        }
        self.total_hooks += 1;
        let entry = RenderHookEntry {
            id: registration.id,
            slot: slot.clone(),
            scope: registration.scope,
            weight: registration.weight,
            seq,
            predicate: registration.predicate,
            render: registration.render,
        };
        let bucket = self.buckets.entry(slot).or_default();
        let insert_at = bucket
            .binary_search_by_key(&(entry.weight, entry.seq), |item| (item.weight, item.seq))
            .unwrap_or_else(|index| index);
        bucket.insert(insert_at, entry);
        self
    }

    pub fn register<F>(&mut self, slot: impl Into<RenderHookSlot>, f: F) -> &mut Self
    where
        F: Fn(&RenderHookCtx<'_>, &mut RenderSink<'_>) + Send + Sync + 'static,
    {
        self.add(RenderHookRegistration::new(slot, f))
    }

    pub fn extend(&mut self, other: &RenderHookRegistry) -> &mut Self {
        let mut entries: Vec<&RenderHookEntry> = other
            .buckets
            .values()
            .flat_map(|bucket| bucket.iter())
            .collect();
        entries.sort_by_key(|entry| entry.seq);
        for entry in entries {
            let seq = self.next_seq;
            self.next_seq = self.next_seq.saturating_add(1);
            if entry.slot.is_document() {
                self.document_hook_count += 1;
            }
            self.total_hooks += 1;
            let mut cloned = entry.clone();
            cloned.seq = seq;
            let bucket = self.buckets.entry(cloned.slot.clone()).or_default();
            let insert_at = bucket
                .binary_search_by_key(&(cloned.weight, cloned.seq), |item| (item.weight, item.seq))
                .unwrap_or_else(|index| index);
            bucket.insert(insert_at, cloned);
        }
        self
    }

    pub fn has_slot(&self, slot: &RenderHookSlot) -> bool {
        self.buckets
            .get(slot)
            .is_some_and(|bucket| !bucket.is_empty())
    }

    pub fn has_any_document_hook(&self) -> bool {
        self.document_hook_count > 0
    }

    pub fn render_slot_to(
        &self,
        slot: &RenderHookSlot,
        ctx: &RenderHookCtx<'_>,
        pre_rendered: &[PreRenderedHook],
        sink: &mut RenderSink<'_>,
    ) -> bool {
        let bucket = self.buckets.get(slot).map(Vec::as_slice).unwrap_or(&[]);
        let has_pre = pre_rendered.iter().any(|item| &item.slot == slot);
        if bucket.is_empty() && !has_pre {
            return false;
        }
        let start_len = sink.buf.len();
        if !has_pre {
            for entry in bucket {
                if !entry.scope.matches(&ctx.ambient) {
                    continue;
                }
                if entry
                    .predicate
                    .as_ref()
                    .is_some_and(|predicate| !predicate(ctx))
                {
                    continue;
                }
                (entry.render)(ctx, sink);
            }
            return sink.buf.len() > start_len;
        }
        enum Source<'a> {
            Sync(&'a RenderHookEntry),
            Pre(&'a PreRenderedHook),
        }
        let mut merged: Vec<(i32, u64, Source<'_>)> = Vec::new();
        for entry in bucket {
            if !entry.scope.matches(&ctx.ambient) {
                continue;
            }
            if entry
                .predicate
                .as_ref()
                .is_some_and(|predicate| !predicate(ctx))
            {
                continue;
            }
            merged.push((entry.weight, entry.seq, Source::Sync(entry)));
        }
        for item in pre_rendered {
            if &item.slot == slot {
                merged.push((item.weight, item.seq, Source::Pre(item)));
            }
        }
        merged.sort_by_key(|(weight, seq, _)| (*weight, *seq));
        for (_, _, source) in merged {
            match source {
                Source::Sync(entry) => (entry.render)(ctx, sink),
                Source::Pre(item) => {
                    sink.buf.push_raw(&item.html);
                    sink.assets.extend_assets(&item.assets);
                }
            }
        }
        sink.buf.len() > start_len
    }
}

impl Debug for RenderHookRegistry {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RenderHookRegistry")
            .field("buckets", &self.buckets.len())
            .field("total_hooks", &self.total_hooks)
            .field("document_hook_count", &self.document_hook_count)
            .finish()
    }
}

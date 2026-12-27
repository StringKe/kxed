//! page region（`lc-{page}`）的共享缓冲区渲染、BlockSnapshot 捕获与断线重连 Patch 历史环。

mod attrs;
#[cfg(test)]
mod attrs_tests;
mod auto_diff;
mod html;
mod region_diff;
mod scan;
#[cfg(test)]
mod scan_tests;
mod slots;
#[cfg(test)]
mod tests;

pub(in crate::runtime) use auto_diff::{auto_hydrate_manifest, diff_auto_slots};
pub(in crate::runtime) use region_diff::diff_html_regions;

use crate::store::rendered::RenderedCollections;
use crate::{
    AssetCollector, BlockSnapshot, ComponentBox, HtmlBuffer, JsonPatchFrame, RenderCtx,
    RenderOperation, RenderSink, ScopedRuntime, Viewer, with_runtime,
};
use std::collections::{BTreeSet, VecDeque};

/// 只由 `LivecellRuntime::set_host_limits` 设置的两个限额，不进 LivecellLimits：同一项有两个来源时宿主注入会静默覆盖构造值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::runtime) struct HostLimits {
    pub(in crate::runtime) max_store_bytes: usize,
    pub(in crate::runtime) max_pending_uploads: usize,
}

impl Default for HostLimits {
    fn default() -> Self {
        Self {
            max_store_bytes: 256 * 1024,
            max_pending_uploads: 256,
        }
    }
}

/// store 快照的渲染策略。`known_sensitive` 跨渲染累积：Wizard 的非活动 step 与 visible(false) 分支这次根本不渲染，只用本次收集到的标记会把上一步的明文放回快照。
pub(in crate::runtime) struct Snapshot<'a> {
    pub(in crate::runtime) restore: bool,
    pub(in crate::runtime) max_store_bytes: usize,
    pub(in crate::runtime) known_sensitive: &'a mut BTreeSet<String>,
    /// 只保留本次渲染的登记：没渲染出来的集合没有可点的按钮，也不能被引用。
    pub(in crate::runtime) collections: &'a mut RenderedCollections,
    /// 跨渲染累积的长字段声明：快照超限时先剔除它们。
    pub(in crate::runtime) long: &'a mut crate::store::LongFields,
    pub(in crate::runtime) language: &'a crate::Language,
    pub(in crate::runtime) push_transport: Option<crate::PushTransport>,
    #[cfg(feature = "sdui")]
    pub(in crate::runtime) rich_text: std::sync::Arc<crate::sdui::rich_text::Settings>,
}

pub(in crate::runtime) struct RenderedPage {
    pub(in crate::runtime) html: String,
    pub(in crate::runtime) view_assets: kxed_view::Assets,
    pub(in crate::runtime) snapshot: Option<BlockSnapshot>,
}

pub(in crate::runtime) fn render_page<'a>(
    component: &ComponentBox,
    reactive: &mut ScopedRuntime,
    ctx: RenderCtx<'a>,
    viewer: &Viewer,
    operation: RenderOperation,
    field_store: &serde_json::Value,
    snapshot: Snapshot<'a>,
) -> RenderedPage {
    let Snapshot {
        restore,
        max_store_bytes,
        known_sensitive,
        collections,
        long,
        language,
        push_transport,
        #[cfg(feature = "sdui")]
        rich_text,
    } = snapshot;
    #[cfg(feature = "sdui")]
    let _rich_text = crate::sdui::rich_text::enter_page(rich_text);
    let page = ctx.component_id();
    let schema_state = crate::store::merge_schema(component.schema_state(), field_store);
    let recovery_proofs = std::sync::Mutex::new(std::collections::BTreeMap::new());
    let mut out = HtmlBuffer::with_capacity(512);
    out.push_static("<div id=\"lc-");
    out.push_attr_escaped(page);
    out.push_static("\" data-livecell-id=\"");
    out.push_attr_escaped(page);
    out.push_static("\"");
    if let Some(push) = push_transport {
        out.push_static(" data-livecell-push-override=\"");
        out.push_static(push.as_str());
        out.push_static("\"");
    }
    let open_tag_insert_pos = out.len();
    out.push_static(">");

    let mut asset_collector = AssetCollector::new();
    let (((block_snapshot, sensitive), rendered), local) = crate::store::local::collect(|| {
        crate::store::rendered::collect(|| {
            crate::store::sensitive::collect(|| {
                let locale_ctx = ctx.with_locale(language.locale(), language.catalog());
                let render_ctx = locale_ctx
                    .with_schema(&schema_state, viewer, operation)
                    .with_restore(restore)
                    .with_recovery_proofs(&recovery_proofs);
                with_runtime(reactive, || {
                    let mut sink = RenderSink::new(&mut out, &mut asset_collector);
                    component.render(render_ctx, &mut sink);
                    component.snapshot(render_ctx)
                })
            })
        })
    });
    known_sensitive.extend(sensitive);
    long.adopt(&rendered);
    *collections = rendered;

    let mut store_truncated = false;
    if restore && field_store.as_object().is_some_and(|map| !map.is_empty()) {
        let paths: Vec<String> = known_sensitive.iter().cloned().collect();
        let redacted = crate::store::sensitive::redact(field_store, &paths);
        let store = redacted.as_ref().unwrap_or(field_store);
        let unpinned = crate::store::snapshot(store);
        let store = unpinned.as_ref().unwrap_or(store);
        if !push_json_script(&mut out, store, max_store_bytes) {
            store_truncated = true;
            if let Some(stripped) = long.strip(store) {
                let _ = push_json_script(&mut out, &stripped, max_store_bytes);
            }
        }
    }
    if !local.is_empty() {
        push_local_fields_script(&mut out, &local);
    }
    out.push_static("</div>");

    let proofs = recovery_proofs
        .into_inner()
        .unwrap_or_else(|e| e.into_inner());
    let mut html = out.into_string();
    if !proofs.is_empty() || store_truncated {
        let mut extra = HtmlBuffer::with_capacity(64);
        if !proofs.is_empty() {
            extra.push_static(" data-livecell-recovery-proof=\"");
            for (idx, (scope, proof)) in proofs.into_iter().enumerate() {
                if idx > 0 {
                    extra.push_static(",");
                }
                extra.push_attr_escaped(&scope);
                extra.push_static("=");
                extra.push_attr_escaped(&proof);
            }
            extra.push_static("\"");
        }
        if store_truncated {
            extra.push_static(" data-livecell-store-truncated=\"1\"");
        }
        html.insert_str(open_tag_insert_pos, extra.as_str());
    }

    RenderedPage {
        html,
        view_assets: asset_collector.finish(),
        snapshot: block_snapshot,
    }
}

/// 把 `field_store` 序列化成浏览器可 `JSON.parse` 的 raw-text script 节点。
/// 返回 `None` 表示超出预算：调用方剔除长字段再试，仍超出则省略该块；两种情况都标记 truncated 让恢复 fail-loud。
#[cfg(test)]
pub(crate) fn encode_json_script(store: &serde_json::Value, max_bytes: usize) -> Option<String> {
    let mut buf = HtmlBuffer::with_capacity(128);
    push_json_script(&mut buf, store, max_bytes).then(|| buf.into_string())
}

fn push_json_script(out: &mut HtmlBuffer, store: &serde_json::Value, max_bytes: usize) -> bool {
    let json = serde_json::to_string(store).expect("field store always serializes");
    if json.len() > max_bytes {
        return false;
    }
    out.push_static(
        "<script type=\"application/json\" data-livecell-store data-livecell-key=\"lc-store\">",
    );
    push_escaped_raw_text(out, &json);
    out.push_static("</script>");
    true
}

/// 选中后不必通知服务端的字段路径，浏览器据此决定点选是只写本地还是发命令。
fn push_local_fields_script(out: &mut HtmlBuffer, paths: &[String]) {
    let json = serde_json::to_string(paths).expect("field paths always serialize");
    out.push_static(
        "<script type=\"application/json\" data-livecell-local data-livecell-key=\"lc-local\">",
    );
    push_escaped_raw_text(out, &json);
    out.push_static("</script>");
}

/// script raw-text 里 `</` 会提前闭合元素、`<!--` 会切换解析状态；JSON 字符串内换成 `\u003c` 转义后 `JSON.parse` 结果不变。
fn push_escaped_raw_text(out: &mut HtmlBuffer, content: &str) {
    let bytes = content.as_bytes();
    let mut cursor = 0;
    while let Some(relative) = content[cursor..].find('<') {
        let index = cursor + relative;
        let next = bytes.get(index + 1).copied();
        let hazardous = next == Some(b'/')
            || (next == Some(b'!')
                && bytes.get(index + 2) == Some(&b'-')
                && bytes.get(index + 3) == Some(&b'-'));
        out.push_raw(&content[cursor..index]);
        if hazardous {
            out.push_static("\\u003c");
        } else {
            out.push_static("<");
        }
        cursor = index + 1;
    }
    out.push_raw(&content[cursor..]);
}

/// 单页有界增量 Patch 历史环：支持断线重连按 `last_applied_seq` 精准补发，超出容量或字节预算时淘汰旧帧并由调用方回退 `FullSync`。
#[derive(Debug, Default)]
pub(in crate::runtime) struct PatchHistoryRing {
    max_entries: usize,
    max_bytes: usize,
    total_bytes: usize,
    evicted_through: u32,
    entries: VecDeque<(JsonPatchFrame, Vec<crate::AssetDescriptor>, usize)>,
}

impl PatchHistoryRing {
    pub(in crate::runtime) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
            total_bytes: 0,
            evicted_through: 0,
            entries: VecDeque::new(),
        }
    }

    pub(in crate::runtime) fn push(
        &mut self,
        frame: JsonPatchFrame,
        assets: Vec<crate::AssetDescriptor>,
    ) {
        let bytes = if assets.is_empty() {
            frame.to_json_bytes()
        } else {
            serde_json::to_vec(&(&frame, &assets))
        }
        .map_or(usize::MAX, |encoded| encoded.len());
        if bytes > self.max_bytes {
            self.reset_evicted(frame.next_seq);
            return;
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.push_back((frame, assets, bytes));
        while self.entries.len() > self.max_entries || self.total_bytes > self.max_bytes {
            if let Some((evicted, _, evicted_bytes)) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted_bytes);
                self.evicted_through = self.evicted_through.max(evicted.next_seq);
            }
        }
    }

    /// 按浏览器 `last_applied_seq` 补发缺失帧；若游标已落后于淘汰边界或超过当前最新序号，返回 `None` 触发 `FullSync`。
    pub(in crate::runtime) fn replay_since(
        &self,
        last_applied_seq: u32,
        current_seq: u32,
    ) -> Option<(Vec<JsonPatchFrame>, Vec<crate::AssetDescriptor>)> {
        if last_applied_seq > current_seq {
            return None;
        }
        if last_applied_seq == current_seq {
            return Some((Vec::new(), Vec::new()));
        }
        if last_applied_seq < self.evicted_through {
            return None;
        }
        let mut frames = Vec::new();
        let mut assets = Vec::new();
        let mut expected = last_applied_seq;
        for (frame, descriptors, _) in &self.entries {
            if frame.next_seq <= last_applied_seq {
                continue;
            }
            if frame.base_seq != expected {
                return None;
            }
            expected = frame.next_seq;
            frames.push(frame.clone());
            assets.extend_from_slice(descriptors);
        }
        (expected == current_seq).then_some((frames, assets))
    }

    pub(in crate::runtime) fn reset_evicted(&mut self, current_seq: u32) {
        self.entries.clear();
        self.total_bytes = 0;
        self.evicted_through = self.evicted_through.max(current_seq);
    }
}

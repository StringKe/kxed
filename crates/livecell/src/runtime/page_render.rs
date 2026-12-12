//! page region（`lc-{page}`）的共享缓冲区渲染、BlockSnapshot 捕获与断线重连 Patch 历史环。

use crate::store::rendered::RenderedCollections;
use crate::{
    with_runtime, AssetCollector, BlockSnapshot, ComponentBox, HtmlBuffer, JsonPatchFrame,
    RenderCtx, RenderOperation, RenderSink, ScopedRuntime, Viewer,
};
use std::collections::{BTreeSet, VecDeque};

/// 只由 `LivecellRuntime::set_host_limits` 设置的两个限额，不进 LivecellLimits：同一项有两个来源时宿主注入会静默覆盖构造值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HostLimits {
    pub(super) max_store_bytes: usize,
    pub(super) max_pending_uploads: usize,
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
pub(super) struct Snapshot<'a> {
    pub(super) restore: bool,
    pub(super) max_store_bytes: usize,
    pub(super) known_sensitive: &'a mut BTreeSet<String>,
    /// 只保留本次渲染的登记：没渲染出来的集合没有可点的按钮，也不能被引用。
    pub(super) collections: &'a mut RenderedCollections,
    pub(super) language: &'a crate::Language,
}

pub(super) struct RenderedPage {
    pub(super) html: String,
    pub(super) view_assets: kxed_view::Assets,
    pub(super) snapshot: Option<BlockSnapshot>,
}

pub(super) fn render_page<'a>(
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
        language,
    } = snapshot;
    let page = ctx.component_id();
    let schema_state = crate::store::merge_schema(component.schema_state(), field_store);
    let recovery_proof = std::sync::OnceLock::new();
    let mut body_buf = HtmlBuffer::with_capacity(512);
    let mut asset_collector = AssetCollector::new();
    let ((block_snapshot, sensitive), rendered) = crate::store::rendered::collect(|| {
        crate::store::sensitive::collect(|| {
            let locale_ctx = ctx.with_locale(language.locale(), language.catalog());
            let render_ctx = locale_ctx
                .with_schema(&schema_state, viewer, operation)
                .with_restore(restore)
                .with_recovery_proof(&recovery_proof);
            with_runtime(reactive, || {
                let mut sink = RenderSink::new(&mut body_buf, &mut asset_collector);
                component.render(render_ctx, &mut sink);
                component.snapshot(render_ctx)
            })
        })
    });
    known_sensitive.extend(sensitive);
    *collections = rendered;

    let store_script = if restore && field_store.as_object().is_some_and(|map| !map.is_empty()) {
        // 快照是客户端写进 field_store 的值的回显，组件 state 的条目只以身份或指纹引用出现，挂在 page region 尾部供浏览器重挂时整块抓取。敏感字段在渲染期登记，序列化前整条剔除。
        let paths: Vec<String> = known_sensitive.iter().cloned().collect();
        let redacted = crate::store::sensitive::redact(field_store, &paths);
        let store = redacted.as_ref().unwrap_or(field_store);
        let unpinned = crate::store::snapshot(store);
        let store = unpinned.as_ref().unwrap_or(store);
        Some(encode_json_script(store, max_store_bytes))
    } else {
        None
    };

    let mut out = HtmlBuffer::with_capacity(body_buf.len() + 128);
    out.push_static("<div id=\"lc-");
    out.push_attr_escaped(page);
    out.push_static("\" data-livecell-id=\"");
    out.push_attr_escaped(page);
    out.push_static("\"");
    if let Some(proof) = recovery_proof.into_inner() {
        out.push_static(" data-livecell-recovery-proof=\"");
        out.push_attr_escaped(&proof);
        out.push_static("\"");
    }
    if matches!(store_script, Some(None)) {
        out.push_static(" data-livecell-store-truncated=\"1\"");
    }
    out.push_static(">");
    out.push_raw(body_buf.as_str());
    if let Some(Some(script)) = store_script {
        out.push_raw(&script);
    }
    out.push_static("</div>");

    RenderedPage {
        html: out.into_string(),
        view_assets: asset_collector.finish(),
        snapshot: block_snapshot,
    }
}

/// 把 `field_store` 序列化成浏览器可 `JSON.parse` 的 raw-text script 节点。
/// 返回 `None` 表示快照超出预算：渲染 fail-open（省略该块），由调用方标记 truncated 让恢复 fail-loud。
pub(crate) fn encode_json_script(store: &serde_json::Value, max_bytes: usize) -> Option<String> {
    let json = serde_json::to_string(store).expect("field store always serializes");
    if json.len() > max_bytes {
        return None;
    }
    let body = escape_raw_text(&json);
    Some(format!(
        "<script type=\"application/json\" data-livecell-store data-livecell-key=\"lc-store\">{body}</script>"
    ))
}

/// script raw-text 里 `</` 会提前闭合元素、`<!--` 会切换解析状态；JSON 字符串内换成 `\u003c` 转义后 `JSON.parse` 结果不变。
fn escape_raw_text(content: &str) -> String {
    let bytes = content.as_bytes();
    let mut output = String::with_capacity(content.len());
    let mut cursor = 0;
    while let Some(relative) = content[cursor..].find('<') {
        let index = cursor + relative;
        let next = bytes.get(index + 1).copied();
        let hazardous = next == Some(b'/')
            || (next == Some(b'!')
                && bytes.get(index + 2) == Some(&b'-')
                && bytes.get(index + 3) == Some(&b'-'));
        output.push_str(&content[cursor..index]);
        if hazardous {
            output.push_str("\\u003c");
        } else {
            output.push('<');
        }
        cursor = index + 1;
    }
    output.push_str(&content[cursor..]);
    output
}

/// 单页有界增量 Patch 历史环：支持断线重连按 `last_applied_seq` 精准补发，超出容量或字节预算时淘汰旧帧并由调用方回退 `FullSync`。
#[derive(Debug, Default)]
pub(super) struct PatchHistoryRing {
    max_entries: usize,
    max_bytes: usize,
    total_bytes: usize,
    evicted_through: u32,
    entries: VecDeque<(JsonPatchFrame, usize)>,
}

impl PatchHistoryRing {
    pub(super) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
            total_bytes: 0,
            evicted_through: 0,
            entries: VecDeque::new(),
        }
    }

    pub(super) fn push(&mut self, frame: JsonPatchFrame) {
        let bytes = frame
            .to_json_bytes()
            .map(|encoded| encoded.len())
            .unwrap_or(0);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.push_back((frame, bytes));
        while self.entries.len() > self.max_entries
            || (self.entries.len() > 1 && self.total_bytes > self.max_bytes)
        {
            if let Some((evicted, evicted_bytes)) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted_bytes);
                self.evicted_through = self.evicted_through.max(evicted.next_seq);
            }
        }
    }

    /// 按浏览器 `last_applied_seq` 补发缺失帧；若游标已落后于淘汰边界或超过当前最新序号，返回 `None` 触发 `FullSync`。
    pub(super) fn replay_since(
        &self,
        last_applied_seq: u32,
        current_seq: u32,
    ) -> Option<Vec<JsonPatchFrame>> {
        if last_applied_seq > current_seq {
            return None;
        }
        if last_applied_seq == current_seq {
            return Some(Vec::new());
        }
        if last_applied_seq < self.evicted_through {
            return None;
        }
        let mut frames = Vec::new();
        let mut expected = last_applied_seq;
        for (frame, _) in &self.entries {
            if frame.next_seq <= last_applied_seq {
                continue;
            }
            if frame.base_seq != expected {
                return None;
            }
            expected = frame.next_seq;
            frames.push(frame.clone());
        }
        (expected == current_seq).then_some(frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PatchOp;
    use serde_json::json;

    #[test]
    fn renders_store_script_with_stable_morph_key() {
        let html = encode_json_script(&json!({"name": "alice"}), 1024).unwrap();
        assert_eq!(
            html,
            "<script type=\"application/json\" data-livecell-store data-livecell-key=\"lc-store\">{\"name\":\"alice\"}</script>"
        );
    }

    #[test]
    fn escapes_end_tag_and_comment_openers_inside_strings() {
        let body = encode_json_script(
            &json!({"evil": "</script>alert(1)", "html": "<!-- injected"}),
            4096,
        )
        .unwrap();
        assert!(body.contains("\\u003c/script>alert(1)"));
        assert!(body.contains("\\u003c!-- injected"));
        assert!(!body.contains("</script>alert"));
        let payload = body
            .split_once('>')
            .map(|(_, rest)| rest)
            .and_then(|rest| rest.rsplit_once("</script>"))
            .map(|(json, _)| json)
            .expect("store script body");
        let parsed: serde_json::Value =
            serde_json::from_str(payload).expect("escaped body is still valid JSON");
        assert_eq!(parsed["evil"], json!("</script>alert(1)"));
        assert_eq!(parsed["html"], json!("<!-- injected"));
    }

    #[test]
    fn skips_snapshot_over_the_byte_budget() {
        let store = json!({"name": "a".repeat(64)});
        assert!(encode_json_script(&store, 16).is_none());
        assert!(encode_json_script(&store, 256).is_some());
    }

    #[test]
    fn patch_history_ring_replays_in_window_and_falls_back_when_evicted() {
        let mut ring = PatchHistoryRing::new(2, 4096);
        for seq in 0..3u32 {
            ring.push(JsonPatchFrame {
                base_seq: seq,
                next_seq: seq + 1,
                templates: Vec::new(),
                ops: vec![PatchOp::SetText {
                    slot: 0,
                    text: format!("v{}", seq + 1),
                }],
            });
        }
        assert!(ring.replay_since(0, 3).is_none());
        let replayed = ring.replay_since(1, 3).expect("in-window replay");
        assert_eq!(replayed.len(), 2);
        assert_eq!(replayed[0].next_seq, 2);
        assert_eq!(replayed[1].next_seq, 3);
        assert!(ring.replay_since(3, 3).expect("up-to-date").is_empty());
        assert!(ring.replay_since(4, 3).is_none());
    }
}

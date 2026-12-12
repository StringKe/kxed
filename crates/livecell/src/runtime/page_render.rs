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

    pub(super) fn reset_evicted(&mut self, current_seq: u32) {
        self.entries.clear();
        self.total_bytes = 0;
        self.evicted_through = self.evicted_through.max(current_seq);
    }
}

enum SlotScan<'a> {
    Slot {
        static_end: usize,
        slot_id: u32,
        content: &'a str,
        next_pos: usize,
    },
    End,
    Abort,
}

fn raw_text_close_tag(tag_lower: &str) -> Option<&'static str> {
    match tag_lower {
        "script" => Some("</script"),
        "style" => Some("</style"),
        "textarea" => Some("</textarea"),
        "title" => Some("</title"),
        _ => None,
    }
}

fn find_case_insensitive(haystack: &str, needle_lower: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    'outer: for i in 0..=h.len() - n.len() {
        for j in 0..n.len() {
            if h[i + j].to_ascii_lowercase() != n[j] {
                continue 'outer;
            }
        }
        return Some(i);
    }
    None
}

fn find_tag_end(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut i = 1usize;
    let mut quote: u8 = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn advance_auto_slot_from_tag(tag_open: &str, auto_slot: &mut u32) -> bool {
    let mut scan = tag_open;
    while let Some(pos) = scan.find("data-kx-s=") {
        let before_ok = pos == 0
            || scan.as_bytes()[pos - 1].is_ascii_whitespace()
            || scan.as_bytes()[pos - 1] == b'<';
        let after = &scan[pos + "data-kx-s=".len()..];
        if !before_ok {
            scan = after;
            continue;
        }
        let Some(quote) = after.as_bytes().first().copied() else {
            return false;
        };
        if quote != b'"' && quote != b'\'' {
            return false;
        }
        let inner = &after[1..];
        let Some(end) = inner.find(quote as char) else {
            return false;
        };
        let raw_slots = &inner[..end];
        if raw_slots.is_empty() {
            return false;
        }
        for part in raw_slots.split(',') {
            let Ok(id) = part.trim().parse::<u32>() else {
                return false;
            };
            if id >= *auto_slot {
                let Some(next_auto) = id.checked_add(1) else {
                    return false;
                };
                *auto_slot = next_auto;
            }
        }
        scan = &inner[end + 1..];
    }
    true
}

/// 在 HTML 中定位下一个合法的 `<!--kx:t-->` 或 `<!--kx:t:N-->` 文本槽位（跳过 raw-text/RCDATA 标签内部，遇到 `data-kx-s=` 或 `<!--kx:b:N-->` 同步推进 `auto_slot` 与浏览器水合器保持精确一致）。
fn next_text_slot<'a>(html: &'a str, from: usize, auto_slot: &mut u32) -> SlotScan<'a> {
    let bytes = html.as_bytes();
    let mut cursor = from;
    while cursor < bytes.len() {
        let Some(rel) = html[cursor..].find('<') else {
            break;
        };
        let pos = cursor + rel;
        let rest = &html[pos..];

        if let Some(after_open) = rest.strip_prefix("<!--kx:t") {
            let (slot_id, after_marker, expected_close): (u32, usize, String) =
                if after_open.starts_with("-->") {
                    let id = *auto_slot;
                    let Some(next_auto) = id.checked_add(1) else {
                        return SlotScan::Abort;
                    };
                    *auto_slot = next_auto;
                    (id, pos + "<!--kx:t-->".len(), "<!--/kx:t-->".to_owned())
                } else if let Some(with_colon) = after_open.strip_prefix(':') {
                    let Some(end_rel) = with_colon.find("-->") else {
                        return SlotScan::Abort;
                    };
                    let raw_id = &with_colon[..end_rel];
                    let Ok(id) = raw_id.parse::<u32>() else {
                        return SlotScan::Abort;
                    };
                    if id >= *auto_slot {
                        let Some(next_auto) = id.checked_add(1) else {
                            return SlotScan::Abort;
                        };
                        *auto_slot = next_auto;
                    }
                    let marker_len = "<!--kx:t:".len() + end_rel + "-->".len();
                    (id, pos + marker_len, format!("<!--/kx:t:{raw_id}-->"))
                } else {
                    // 其他以 <!--kx:t 开头的注释
                    let Some(comment_end) = rest.find("-->") else {
                        return SlotScan::Abort;
                    };
                    cursor = pos + comment_end + 3;
                    continue;
                };

            let tail = &html[after_marker..];
            let Some(close_rel) = tail.find(&expected_close) else {
                return SlotScan::Abort;
            };
            let content = &tail[..close_rel];
            // 仅纯文本槽位允许走 SetText；若含 `<`（例如 raw HTML 片段或嵌套注释）则平滑回退 Morph
            if content.contains('<') {
                return SlotScan::Abort;
            }
            return SlotScan::Slot {
                static_end: pos,
                slot_id,
                content,
                next_pos: after_marker + close_rel + expected_close.len(),
            };
        }

        if let Some(after_block) = rest.strip_prefix("<!--kx:b:") {
            let Some(end_rel) = after_block.find("-->") else {
                return SlotScan::Abort;
            };
            let raw_bid = &after_block[..end_rel];
            if let Ok(bid) = raw_bid.parse::<u32>() {
                if bid >= *auto_slot {
                    let Some(next_auto) = bid.checked_add(1) else {
                        return SlotScan::Abort;
                    };
                    *auto_slot = next_auto;
                }
            }
            let open_tag = format!("<!--kx:b:{raw_bid}-->");
            let close_tag = format!("<!--/kx:b:{raw_bid}-->");
            let mut depth = 1usize;
            let mut scan = pos + open_tag.len();
            while scan < bytes.len() {
                let next_open = html[scan..].find(&open_tag).map(|i| scan + i);
                let next_close = html[scan..].find(&close_tag).map(|i| scan + i);
                match (next_open, next_close) {
                    (Some(o), Some(c)) if o < c => {
                        depth += 1;
                        scan = o + open_tag.len();
                    }
                    (_, Some(c)) => {
                        depth -= 1;
                        scan = c + close_tag.len();
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => return SlotScan::Abort,
                }
            }
            if depth != 0 {
                return SlotScan::Abort;
            }
            cursor = scan;
            continue;
        }

        if rest.starts_with("<!--/kx:b:")
            || rest.starts_with("<!--kx:k:")
            || rest.starts_with("<!--/kx:k:")
        {
            return SlotScan::Abort;
        }

        if rest.starts_with("<!--") {
            let Some(comment_end) = rest.find("-->") else {
                return SlotScan::Abort;
            };
            cursor = pos + comment_end + 3;
            continue;
        }

        // 检查开标签：同步 data-kx-s 元素槽位编号，并跳过 raw-text / RCDATA 标签体（script/style/textarea/title）
        if bytes
            .get(pos + 1)
            .is_some_and(|b| b.is_ascii_alphabetic())
        {
            let mut tag_end = pos + 1;
            while tag_end < bytes.len() && bytes[tag_end].is_ascii_alphanumeric() {
                tag_end += 1;
            }
            let Some(open_gt) = find_tag_end(rest) else {
                return SlotScan::Abort;
            };
            let tag_open = &rest[..=open_gt];
            if tag_open.contains("data-kx-s=") && !advance_auto_slot_from_tag(tag_open, auto_slot) {
                return SlotScan::Abort;
            }
            let tag_lower = html[pos + 1..tag_end].to_ascii_lowercase();
            if let Some(close_needle) = raw_text_close_tag(&tag_lower) {
                let body_start = pos + open_gt + 1;
                let Some(close_rel) = find_case_insensitive(&html[body_start..], close_needle)
                else {
                    return SlotScan::Abort;
                };
                let close_start = body_start + close_rel;
                let Some(close_gt) = html[close_start..].find('>') else {
                    return SlotScan::Abort;
                };
                cursor = close_start + close_gt + 1;
                continue;
            }
            cursor = pos + open_gt + 1;
            continue;
        }

        cursor = pos + 1;
    }

    SlotScan::End
}

fn html_unescape(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut cursor = 0;
    while let Some(rel) = raw[cursor..].find('&') {
        let start = cursor + rel;
        out.push_str(&raw[cursor..start]);
        let rest = &raw[start + 1..];
        if let Some(semi) = rest.find(';') {
            let entity = &rest[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with('#') => {
                    let num = &entity[1..];
                    let code = if let Some(hex) = num.strip_prefix(['x', 'X']) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        num.parse::<u32>().ok()
                    };
                    code.and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                cursor = start + 1 + semi + 1;
                continue;
            }
        }
        out.push('&');
        cursor = start + 1;
    }
    out.push_str(&raw[cursor..]);
    out
}

/// 统计 HTML 中可安全自动增量更新的 `<!--kx:t-->` 文本槽位总数；若不可增量（无槽位或含元素槽位）返回 0。
pub(super) fn count_auto_text_slots(html: &str) -> u32 {
    let mut pos = 0;
    let mut auto_slot = 0u32;
    let mut count = 0u32;
    loop {
        match next_text_slot(html, pos, &mut auto_slot) {
            SlotScan::Slot { next_pos, .. } => {
                count = count.saturating_add(1);
                pos = next_pos;
            }
            SlotScan::End => return count,
            SlotScan::Abort => return 0,
        }
    }
}

/// 为未实现 `snapshot()` 的组件生成首屏 `HydrateManifest`（仅当存在可增量文本槽位时返回 `Some`）。
pub(super) fn auto_hydrate_manifest(html: &str) -> Option<crate::HydrateManifest> {
    let slot_count = count_auto_text_slots(html);
    (slot_count > 0).then_some(crate::HydrateManifest {
        version: 1,
        seq: 0,
        root_template: kxed_view::WireTemplateId(0),
        slot_count,
        templates: Vec::new(),
    })
}

/// 零依赖 O(N) 文本槽位 Diff：静态骨架逐字节一致且仅 `<!--kx:t-->` 纯文本槽位变化时，返回最小 `SetText` 指令列表；结构变更则平滑返回 `None` 回退 `Effect::Morph`。
pub(super) fn diff_text_slots(old_html: &str, new_html: &str) -> Option<Vec<crate::PatchOp>> {
    let mut old_pos = 0usize;
    let mut new_pos = 0usize;
    let mut old_auto = 0u32;
    let mut new_auto = 0u32;
    let mut slot_count = 0u32;
    let mut ops = Vec::new();

    loop {
        match (
            next_text_slot(old_html, old_pos, &mut old_auto),
            next_text_slot(new_html, new_pos, &mut new_auto),
        ) {
            (
                SlotScan::Slot {
                    static_end: o_end,
                    slot_id: o_id,
                    content: o_text,
                    next_pos: o_next,
                },
                SlotScan::Slot {
                    static_end: n_end,
                    slot_id: n_id,
                    content: n_text,
                    next_pos: n_next,
                },
            ) => {
                if o_id != n_id || old_html[old_pos..o_end] != new_html[new_pos..n_end] {
                    return None;
                }
                slot_count = slot_count.saturating_add(1);
                if o_text != n_text {
                    ops.push(crate::PatchOp::SetText {
                        slot: n_id,
                        text: html_unescape(n_text),
                    });
                }
                old_pos = o_next;
                new_pos = n_next;
            }
            (SlotScan::End, SlotScan::End) => {
                if slot_count == 0 || old_html[old_pos..] != new_html[new_pos..] {
                    return None;
                }
                return Some(ops);
            }
            _ => return None,
        }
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
        ring.reset_evicted(3);
        assert!(ring.replay_since(1, 3).is_none());
        assert!(ring.replay_since(3, 3).expect("after reset").is_empty());
    }

    #[test]
    fn diff_text_slots_handles_entities_raw_text_and_structural_fallbacks() {
        let old = "<div><h1><!--kx:t-->A &amp; B<!--/kx:t--></h1><textarea><!--kx:t-->raw<!--/kx:t--></textarea><p><!--kx:t-->ok<!--/kx:t--></p></div>";
        let new = "<div><h1><!--kx:t-->C &lt; D<!--/kx:t--></h1><textarea><!--kx:t-->raw<!--/kx:t--></textarea><p><!--kx:t-->ok<!--/kx:t--></p></div>";
        let ops = diff_text_slots(old, new).expect("only text slot 0 changed");
        assert_eq!(
            ops,
            vec![PatchOp::SetText {
                slot: 0,
                text: "C < D".into(),
            }]
        );

        // Changing textarea body falls back to Morph
        let changed_textarea = old.replace("raw", "edited");
        assert!(diff_text_slots(old, &changed_textarea).is_none());

        // Plain HTML without kx:t markers falls back to Morph
        assert!(diff_text_slots("<div>1</div>", "<div>2</div>").is_none());

        // Raw HTML inside a slot falls back to Morph
        let raw_in_slot = "<div><!--kx:t--><b>hi</b><!--/kx:t--></div>";
        assert!(diff_text_slots("<div><!--kx:t-->hi<!--/kx:t--></div>", raw_in_slot).is_none());

        // Element slot attribute (data-kx-s=) advances auto_slot to stay aligned with browser hydration;
        // text changes after an unchanged dynamic-attr element emit SetText with the shifted slot ID,
        // while attribute changes fall back to Morph.
        let with_el_slot_old = "<div data-x=\"1\" data-kx-s=\"0\"><!--kx:t-->a<!--/kx:t--></div>";
        let with_el_slot_new = "<div data-x=\"1\" data-kx-s=\"0\"><!--kx:t-->b<!--/kx:t--></div>";
        assert_eq!(
            diff_text_slots(with_el_slot_old, with_el_slot_new),
            Some(vec![PatchOp::SetText {
                slot: 1,
                text: "b".into(),
            }])
        );
        let with_el_attr_changed = "<div data-x=\"2\" data-kx-s=\"0\"><!--kx:t-->a<!--/kx:t--></div>";
        assert!(diff_text_slots(with_el_slot_old, with_el_attr_changed).is_none());

        // Block / keyed-list anchors have nested slot scopes: changes inside fall back to Morph,
        // while top-level text after a block advances autoSlot past the block's slot ID.
        let with_block =
            "<div><!--kx:b:0--><span><!--kx:t-->a<!--/kx:t--></span><!--/kx:b:0--></div>";
        let with_block_changed =
            "<div><!--kx:b:0--><span><!--kx:t-->b<!--/kx:t--></span><!--/kx:b:0--></div>";
        assert!(diff_text_slots(with_block, with_block_changed).is_none());
        assert_eq!(count_auto_text_slots(with_block), 0);

        let block_then_text_old = "<div><!--kx:b:0--><span><!--kx:t-->a<!--/kx:t--></span><!--/kx:b:0--><p><!--kx:t-->tail1<!--/kx:t--></p></div>";
        let block_then_text_new = "<div><!--kx:b:0--><span><!--kx:t-->a<!--/kx:t--></span><!--/kx:b:0--><p><!--kx:t-->tail2<!--/kx:t--></p></div>";
        assert_eq!(
            diff_text_slots(block_then_text_old, block_then_text_new),
            Some(vec![PatchOp::SetText {
                slot: 1,
                text: "tail2".into(),
            }])
        );
    }
}

//! 进程内按查看者隔离的内存环形缓冲 `DebugStore` 与面板聚合封存逻辑。

use kxed_core::debug_trace::{
    DebugTraceSnapshot, TracePanelDescriptor, TracePanelSnapshot, TraceRegistry, TraceSeverity,
    TraceSpanRecord, TraceThresholds,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 单个面板发往前端的完整载荷（描述元数据 + 聚合快照）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DebugPanelPayload {
    pub descriptor: TracePanelDescriptor,
    pub snapshot: TracePanelSnapshot,
}

/// 列表接口返回的轻量摘要条目（不含完整 Span/SQL 明细）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DebugTraceSummary {
    pub trace_id: String,
    pub method: String,
    pub route: String,
    pub request_id: String,
    pub status: u16,
    pub duration_ms: f64,
    pub response_bytes: usize,
    pub recorded_at_ms: u64,
    pub warnings: usize,
    pub truncated: bool,
    pub badges: BTreeMap<String, String>,
}

/// 单条完整的受权请求 trace 记录，强制绑定 `owner_subject` 防止跨用户读取。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DebugTraceRecord {
    pub trace_id: String,
    #[serde(skip_serializing)]
    pub owner_subject: String,
    pub method: String,
    pub route: String,
    pub request_id: String,
    pub status: u16,
    pub duration_us: u64,
    pub duration_ms: f64,
    pub response_bytes: usize,
    pub recorded_at_ms: u64,
    pub warnings: usize,
    pub truncated: bool,
    pub spans: Vec<TraceSpanRecord>,
    pub panels: Vec<DebugPanelPayload>,
}

impl DebugTraceRecord {
    pub fn to_summary(&self) -> DebugTraceSummary {
        let mut badges = BTreeMap::new();
        for panel in &self.panels {
            if !panel.snapshot.badge.is_empty() && panel.snapshot.badge != "0" {
                badges.insert(
                    panel.descriptor.id.to_string(),
                    panel.snapshot.badge.clone(),
                );
            }
        }
        DebugTraceSummary {
            trace_id: self.trace_id.clone(),
            method: self.method.clone(),
            route: self.route.clone(),
            request_id: self.request_id.clone(),
            status: self.status,
            duration_ms: self.duration_ms,
            response_bytes: self.response_bytes,
            recorded_at_ms: self.recorded_at_ms,
            warnings: self.warnings,
            truncated: self.truncated,
            badges,
        }
    }
}

struct StoredTrace {
    stored_at: Instant,
    record: Arc<DebugTraceRecord>,
}

/// 全局有界内存环形缓冲：按 `owner_subject` 隔离读取与清理，并按容量与 TTL 自动淘汰。
pub struct DebugStore {
    max_traces: usize,
    ttl: Duration,
    entries: Mutex<VecDeque<StoredTrace>>,
}

impl DebugStore {
    pub fn new(max_traces: usize, ttl: Duration) -> Self {
        Self {
            max_traces: max_traces.max(1),
            ttl,
            entries: Mutex::new(VecDeque::with_capacity(max_traces.min(256))),
        }
    }

    pub fn push(&self, record: DebugTraceRecord) -> Arc<DebugTraceRecord> {
        let now = Instant::now();
        let record = Arc::new(record);
        let mut guard = self.entries.lock();
        evict_expired(&mut guard, now, self.ttl);
        while guard.len() >= self.max_traces {
            guard.pop_front();
        }
        guard.push_back(StoredTrace {
            stored_at: now,
            record: record.clone(),
        });
        record
    }

    /// 仅列出属于 `owner_subject` 的最近 `limit` 条记录摘要（按最新优先排序）。
    pub fn list_for_owner(&self, owner_subject: &str, limit: usize) -> Vec<DebugTraceSummary> {
        let now = Instant::now();
        let mut guard = self.entries.lock();
        evict_expired(&mut guard, now, self.ttl);
        guard
            .iter()
            .rev()
            .filter(|item| item.record.owner_subject == owner_subject)
            .take(limit.clamp(1, 200))
            .map(|item| item.record.to_summary())
            .collect()
    }

    /// 仅当 `trace_id` 存在、未过期且归属 `owner_subject` 时返回，否则一律 `None`（HTTP 层返回 404）。
    pub fn get_for_owner(
        &self,
        owner_subject: &str,
        trace_id: &str,
    ) -> Option<Arc<DebugTraceRecord>> {
        let now = Instant::now();
        let mut guard = self.entries.lock();
        evict_expired(&mut guard, now, self.ttl);
        guard
            .iter()
            .rev()
            .find(|item| {
                item.record.trace_id == trace_id && item.record.owner_subject == owner_subject
            })
            .map(|item| item.record.clone())
    }

    /// 清空指定查看者自己的所有缓存记录，不影响其他查看者。
    pub fn clear_for_owner(&self, owner_subject: &str) -> usize {
        let mut guard = self.entries.lock();
        let before = guard.len();
        guard.retain(|item| item.record.owner_subject != owner_subject);
        before.saturating_sub(guard.len())
    }
}

fn evict_expired(entries: &mut VecDeque<StoredTrace>, now: Instant, ttl: Duration) {
    while let Some(front) = entries.front() {
        if now.duration_since(front.stored_at) >= ttl {
            entries.pop_front();
        } else {
            break;
        }
    }
}

/// 封存一次请求的原始采集快照：逐一调用 `TraceRegistry` 中各插件自报的聚合器，组装出完整记录。
pub(crate) fn seal_snapshot(
    snapshot: DebugTraceSnapshot,
    registry: &TraceRegistry,
    thresholds: &TraceThresholds,
) -> DebugTraceRecord {
    let recorded_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));

    let descriptors = registry.panels();
    let mut panels = Vec::with_capacity(descriptors.len());
    let mut seen_ids = std::collections::BTreeSet::new();

    for descriptor in descriptors {
        let id = descriptor.id.to_string();
        seen_ids.insert(id.clone());
        let panel_snapshot = if id == "timeline" {
            crate::debug_bar::panels::summarize_timeline(&snapshot, thresholds)
        } else if id == "logs" {
            crate::debug_bar::panels::summarize_logs(&snapshot.logs)
        } else {
            let entries = snapshot.panels.get(&id).map(Vec::as_slice).unwrap_or(&[]);
            registry.summarize_panel(&id, entries, thresholds)
        };
        panels.push(DebugPanelPayload {
            descriptor,
            snapshot: panel_snapshot,
        });
    }

    // 兜底保留未预先声明描述符但仍上报了事件的面板，保证任何自报数据不丢失。
    for (id, entries) in &snapshot.panels {
        if seen_ids.contains(id) || entries.is_empty() {
            continue;
        }
        let descriptor =
            TracePanelDescriptor::new(id.clone(), format!("debug-panel-{id}"), id.clone());
        let panel_snapshot = registry.summarize_panel(id, entries, thresholds);
        panels.push(DebugPanelPayload {
            descriptor,
            snapshot: panel_snapshot,
        });
    }

    let warnings = panels
        .iter()
        .map(|panel| {
            panel.snapshot.warnings.len()
                + usize::from(
                    panel.snapshot.warnings.is_empty()
                        && panel.snapshot.severity >= TraceSeverity::Warn,
                )
        })
        .sum();

    DebugTraceRecord {
        trace_id: snapshot.trace_id,
        owner_subject: snapshot.owner_subject,
        method: snapshot.method,
        route: snapshot.route,
        request_id: snapshot.request_id,
        status: snapshot.status,
        duration_us: snapshot.duration_us,
        duration_ms: (snapshot.duration_us as f64) / 1000.0,
        response_bytes: snapshot.response_bytes,
        recorded_at_ms,
        warnings,
        truncated: snapshot.truncated,
        spans: snapshot.spans,
        panels,
    }
}

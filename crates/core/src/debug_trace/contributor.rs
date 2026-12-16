//! 插件自报 `TraceContributor` 接口与 `AppState` 级 `TraceRegistry`。

use super::types::{
    TraceEntry, TraceGroupSummary, TracePanelDescriptor, TracePanelSnapshot, TraceSeverity,
    TraceThresholds,
};
use crate::plugin::{AppState, PluginError, PluginResult};
use crate::sync::RwLock;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 各插件与运行时模块在各自代码中实现的 trace 能力自报接口。
pub trait TraceContributor: Send + Sync + 'static {
    /// 声明该插件拥有的一个或多个面板元数据。
    fn panels(&self) -> Vec<TracePanelDescriptor>;

    /// 请求封存时将属于 `panel_id` 的原始事件聚合为前端可直接展示的快照；
    /// 默认实现统计事件数、总耗时、严重级别与 `group_key` 重复分组。
    fn summarize(
        &self,
        panel_id: &str,
        entries: &[TraceEntry],
        _thresholds: &TraceThresholds,
    ) -> TracePanelSnapshot {
        let _ = panel_id;
        default_panel_snapshot(entries)
    }
}

/// 通用默认聚合：按事件统计数量、总耗时、最高告警等级与 `group_key` 分组。
pub fn default_panel_snapshot(entries: &[TraceEntry]) -> TracePanelSnapshot {
    let mut total_duration_us = 0_u64;
    let mut severity = TraceSeverity::Normal;
    let mut groups: BTreeMap<String, (usize, u64, u64, TraceSeverity)> = BTreeMap::new();

    for entry in entries {
        total_duration_us = total_duration_us.saturating_add(entry.duration_us);
        if entry.severity > severity {
            severity = entry.severity;
        }
        if let Some(key) = &entry.group_key {
            let slot = groups
                .entry(key.clone())
                .or_insert((0, 0, 0, TraceSeverity::Normal));
            slot.0 += 1;
            slot.1 = slot.1.saturating_add(entry.duration_us);
            slot.2 = slot.2.max(entry.duration_us);
            if entry.severity > slot.3 {
                slot.3 = entry.severity;
            }
        }
    }

    let mut group_summaries: Vec<TraceGroupSummary> = groups
        .into_iter()
        .filter(|(_, (count, _, _, _))| *count > 1)
        .map(
            |(key, (count, total, max_us, group_sev))| TraceGroupSummary {
                key,
                count,
                total_duration_us: total,
                max_duration_us: max_us,
                severity: group_sev,
            },
        )
        .collect();
    group_summaries.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| b.total_duration_us.cmp(&a.total_duration_us))
    });

    TracePanelSnapshot {
        badge: entries.len().to_string(),
        count: entries.len(),
        total_duration_us,
        severity,
        groups: group_summaries,
        entries: entries.to_vec(),
        ..TracePanelSnapshot::default()
    }
}

/// 进程内挂载到 `AppState` 的插件 trace 注册表；各插件在 `build`/`start` 中独立注册，互不耦合。
#[derive(Default)]
pub struct TraceRegistry {
    contributors: RwLock<Vec<Arc<dyn TraceContributor>>>,
}

impl TraceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 从 `AppState` 读取已有注册表，若尚未创建则惰性初始化，消除插件注册顺序依赖。
    pub fn for_state(state: &AppState) -> PluginResult<Arc<Self>> {
        if let Some(existing) = state.get::<Self>() {
            return Ok(existing);
        }
        match state.insert("kxed::debug_trace", Self::new()) {
            Ok(created) => Ok(created),
            Err(PluginError::DuplicateState { .. }) => state.require::<Self>(),
            Err(other) => Err(other),
        }
    }

    /// 注册一个插件自报的 `TraceContributor`。
    pub fn register(&self, contributor: Arc<dyn TraceContributor>) {
        self.contributors.write().push(contributor);
    }

    /// 列出所有已注册面板元数据（按 `order`、`id` 稳定排序，同 ID 后注册者合并保留首个元数据）。
    pub fn panels(&self) -> Vec<TracePanelDescriptor> {
        let contributors = self.contributors.read();
        let mut by_id: BTreeMap<String, TracePanelDescriptor> = BTreeMap::new();
        for contributor in contributors.iter() {
            for panel in contributor.panels() {
                by_id.entry(panel.id.to_string()).or_insert(panel);
            }
        }
        let mut out: Vec<TracePanelDescriptor> = by_id.into_values().collect();
        out.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        out
    }

    /// 调用声明了 `panel_id` 的插件聚合并生成该面板快照；若事件来自未声明面板则走通用默认聚合。
    pub fn summarize_panel(
        &self,
        panel_id: &str,
        entries: &[TraceEntry],
        thresholds: &TraceThresholds,
    ) -> TracePanelSnapshot {
        let contributors = self.contributors.read();
        for contributor in contributors.iter() {
            if contributor
                .panels()
                .iter()
                .any(|panel| panel.id.as_ref() == panel_id)
            {
                return contributor.summarize(panel_id, entries, thresholds);
            }
        }
        default_panel_snapshot(entries)
    }
}

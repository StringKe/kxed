//! 插件自报 trace 面板、事件、聚合快照与页面注入契约类型。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// 面板所属分组，决定前端 Tab 栏的逻辑归类。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TracePanelCategory {
    #[default]
    Core,
    Data,
    Render,
    Security,
    Integration,
    Custom,
}

/// 面板内置视图形态；插件需要专属交互时可设为 `Custom` 并注册前端渲染器。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TracePanelView {
    Timeline,
    #[default]
    Table,
    KeyValue,
    Logs,
    Custom,
}

/// 表格单元格语义渲染格式，前端据此渲染代码高亮、耗时、字节数或状态徽章。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceColumnFormat {
    #[default]
    Text,
    Code,
    Duration,
    Bytes,
    Badge,
    Status,
    Json,
}

/// 事件或预警的严重级别。
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TraceSeverity {
    #[default]
    Normal,
    Info,
    Warn,
    Error,
}

/// 插件自带同源前端资产类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TracePanelAssetKind {
    ModuleScript,
    Stylesheet,
}

/// 插件声明的按需加载同源前端资产（严格遵守 CSP，不支持内联脚本）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TracePanelAsset {
    pub kind: TracePanelAssetKind,
    pub url: Cow<'static, str>,
}

/// 通用表格列声明。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceColumnSpec {
    pub key: Cow<'static, str>,
    pub label_key: Cow<'static, str>,
    pub default_label: Cow<'static, str>,
    #[serde(default)]
    pub format: TraceColumnFormat,
}

impl TraceColumnSpec {
    pub fn new(
        key: impl Into<Cow<'static, str>>,
        label_key: impl Into<Cow<'static, str>>,
        default_label: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            key: key.into(),
            label_key: label_key.into(),
            default_label: default_label.into(),
            format: TraceColumnFormat::Text,
        }
    }

    pub fn with_format(mut self, format: TraceColumnFormat) -> Self {
        self.format = format;
        self
    }
}

/// 面板元数据：由各插件自报，前端据此动态渲染 Tab 与内容区。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TracePanelDescriptor {
    pub id: Cow<'static, str>,
    pub label_key: Cow<'static, str>,
    pub default_label: Cow<'static, str>,
    #[serde(default)]
    pub category: TracePanelCategory,
    #[serde(default)]
    pub order: i32,
    #[serde(default)]
    pub view: TracePanelView,
    #[serde(default)]
    pub columns: Vec<TraceColumnSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renderer: Option<Cow<'static, str>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<TracePanelAsset>,
}

impl TracePanelDescriptor {
    pub fn new(
        id: impl Into<Cow<'static, str>>,
        label_key: impl Into<Cow<'static, str>>,
        default_label: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            id: id.into(),
            label_key: label_key.into(),
            default_label: default_label.into(),
            category: TracePanelCategory::Core,
            order: 100,
            view: TracePanelView::Table,
            columns: Vec::new(),
            renderer: None,
            assets: Vec::new(),
        }
    }

    pub fn with_category(mut self, category: TracePanelCategory) -> Self {
        self.category = category;
        self
    }

    pub fn with_order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    pub fn with_view(mut self, view: TracePanelView) -> Self {
        self.view = view;
        self
    }

    pub fn with_columns(mut self, columns: Vec<TraceColumnSpec>) -> Self {
        self.columns = columns;
        self
    }

    pub fn with_renderer(mut self, renderer: impl Into<Cow<'static, str>>) -> Self {
        self.renderer = Some(renderer.into());
        self
    }

    pub fn with_assets(mut self, assets: Vec<TracePanelAsset>) -> Self {
        self.assets = assets;
        self
    }
}

/// 单条插件上报事件（进入会话前经过脱敏与体积约束）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TraceEntry {
    pub panel_id: Cow<'static, str>,
    pub event_type: Cow<'static, str>,
    pub offset_us: u64,
    pub duration_us: u64,
    #[serde(default)]
    pub severity: TraceSeverity,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_key: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Value>,
}

impl TraceEntry {
    pub fn new(
        panel_id: impl Into<Cow<'static, str>>,
        event_type: impl Into<Cow<'static, str>>,
        summary: impl Into<String>,
    ) -> Self {
        Self {
            panel_id: panel_id.into(),
            event_type: event_type.into(),
            offset_us: 0,
            duration_us: 0,
            severity: TraceSeverity::Normal,
            summary: summary.into(),
            group_key: None,
            fields: BTreeMap::new(),
        }
    }

    pub fn with_duration_us(mut self, duration_us: u64) -> Self {
        self.duration_us = duration_us;
        self
    }

    pub fn with_severity(mut self, severity: TraceSeverity) -> Self {
        self.severity = severity;
        self
    }

    pub fn with_group_key(mut self, key: impl Into<String>) -> Self {
        self.group_key = Some(key.into());
        self
    }

    pub fn with_field(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.fields.insert(key.into(), value.into());
        self
    }
}

/// 面板顶部指标卡。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TraceSummaryCard {
    pub label_key: Cow<'static, str>,
    pub default_label: Cow<'static, str>,
    pub value: String,
    #[serde(default)]
    pub severity: TraceSeverity,
}

/// 自动诊断告警（如慢查询、N+1、HTML 体积膨胀、降级壳页等）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TraceWarning {
    pub code: Cow<'static, str>,
    pub message: String,
    #[serde(default)]
    pub severity: TraceSeverity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 按 `group_key` 聚合后的重复统计条目。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TraceGroupSummary {
    pub key: String,
    pub count: usize,
    pub total_duration_us: u64,
    pub max_duration_us: u64,
    #[serde(default)]
    pub severity: TraceSeverity,
}

/// 分组键值对展示段（适用于请求头、Cookie/Session、i18n 等面板）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TraceSection {
    pub title_key: Cow<'static, str>,
    pub default_title: Cow<'static, str>,
    pub items: Vec<(String, Value)>,
}

/// 请求封存后每个面板发往前端的完整数据快照。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TracePanelSnapshot {
    pub badge: String,
    pub count: usize,
    pub total_duration_us: u64,
    #[serde(default)]
    pub severity: TraceSeverity,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<TraceSummaryCard>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<TraceWarning>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<TraceGroupSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<TraceSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<TraceEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
}

/// `tracing` Span 树单条记录（由 DebugTracingLayer 采集）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TraceSpanRecord {
    pub span_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<u64>,
    pub name: String,
    pub target: String,
    pub level: String,
    pub offset_us: u64,
    pub duration_us: u64,
    pub self_us: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Value>,
}

/// 请求作用域内的结构化日志记录。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TraceLogRecord {
    pub offset_us: u64,
    pub level: String,
    pub target: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Value>,
}

/// 供各插件在 `summarize` 阶段读取的预警阈值配置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraceThresholds {
    pub slow_sql_ms: u64,
    pub duplicate_sql_threshold: usize,
    pub large_html_bytes: usize,
    pub record_sql_params: bool,
}

impl Default for TraceThresholds {
    fn default() -> Self {
        Self {
            slow_sql_ms: 50,
            duplicate_sql_threshold: 3,
            large_html_bytes: 256 * 1024,
            record_sql_params: false,
        }
    }
}

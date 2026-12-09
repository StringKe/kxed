//! 外部 Matomo 兼容 JSON 规则快照结构与重载摘要。

mod brands;
mod builtin;
mod compiler;

use crate::client_meta::device::DeviceKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) use compiler::{
    compile_static_regex, expand_template, CompiledAppRule, CompiledBotRule, CompiledBrowserRule,
    CompiledDeviceRule, CompiledOsRule, CompiledRuleSet,
};
pub use compiler::{MAX_REGEX_PATTERN_BYTES, MAX_TOTAL_RULES};

/// 外部 Matomo 兼容 JSON 规则快照结构。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct RuleSnapshot {
    /// 可选规则快照版本号（如日期或构建号）。
    #[serde(default)]
    pub version: Option<String>,
    /// 爬虫与自动化客户端匹配规则。
    #[serde(default)]
    pub bots: Vec<BotRuleSpec>,
    /// 宿主 App WebView 匹配规则。
    #[serde(default)]
    pub apps: Vec<AppRuleSpec>,
    /// 操作系统匹配规则。
    #[serde(default)]
    pub oss: Vec<OsRuleSpec>,
    /// 浏览器与引擎匹配规则。
    #[serde(default)]
    pub browsers: Vec<BrowserRuleSpec>,
    /// 扁平设备型号匹配规则。
    #[serde(default)]
    pub devices: Vec<DeviceRuleSpec>,
    /// Matomo 风格按品牌分组的设备型号规则表。
    #[serde(default)]
    pub brands: BTreeMap<String, BrandGroupSpec>,
}

/// 单条爬虫规则定义。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotRuleSpec {
    pub regex: String,
    pub name: String,
    #[serde(default)]
    pub category: Option<String>,
}

/// 单条 App WebView 规则定义。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppRuleSpec {
    pub regex: String,
    pub name: String,
}

/// 单条操作系统规则定义。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OsRuleSpec {
    pub regex: String,
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
}

/// 单条浏览器规则定义。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserRuleSpec {
    pub regex: String,
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub engine: Option<String>,
}

/// 单条扁平设备规则定义。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceRuleSpec {
    pub regex: String,
    #[serde(default)]
    pub brand: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub device: Option<DeviceKind>,
}

/// Matomo 按品牌分组的设备规则定义。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrandGroupSpec {
    pub regex: String,
    #[serde(default)]
    pub device: Option<DeviceKind>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub models: Vec<BrandModelSpec>,
}

/// 品牌分组内的子型号规则。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrandModelSpec {
    pub regex: String,
    pub model: String,
    #[serde(default)]
    pub device: Option<DeviceKind>,
}

/// 规则重载成功后的摘要信息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleReloadSummary {
    /// 新规则快照版本号（若快照未声明则为 `None`）。
    pub version: Option<String>,
    /// 新规则集包含的总规则条数（含可选内置回退规则）。
    pub rule_count: usize,
}

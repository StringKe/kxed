//! Hub -> Spoke `AppSwitcher` 清单拉取与推送热更新（含生产环境禁回环 URL 校验）。

#[cfg(feature = "mesh")]
mod mesh;

#[cfg(feature = "mesh")]
pub use mesh::{
    FlySwitcherHub, FlySwitcherSpoke, MESH_METHOD_SWITCHER_APPS, MESH_TOPIC_SWITCHER_UPDATED,
};

use super::FlyAccounts;
use kxed_livecell::fly::AppLink;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// 跨应用切换器单条应用入口（支持 Mesh 传输与本地 `AppLink` 互转）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherAppEntry {
    pub slug: String,
    pub name: String,
    pub admin_url: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub order: i32,
}

impl SwitcherAppEntry {
    pub fn into_app_link(self) -> AppLink {
        let mut link = AppLink::new(self.name, self.admin_url)
            .slug(self.slug)
            .order(self.order);
        if let Some(desc) = self.description {
            link = link.description(desc);
        }
        if let Some(category) = self.category {
            link = link.category(category);
        }
        link
    }
}

/// Spoke 拉取切换器清单的空请求体。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherAppsRequest {}

/// Hub 返回或推送的切换器清单快照。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherAppsSnapshot {
    pub entries: Vec<SwitcherAppEntry>,
}

/// 切换器清单扇出推送的单目标失败记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherPublishFailure {
    pub peer: String,
    #[serde(default)]
    pub instance_id: Option<String>,
    pub error: String,
}

/// [`FlySwitcherHub::publish_entries`] 的多副本并发扇出汇总报告。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitcherPublishReport {
    pub total_instances: usize,
    pub delivered_instances: usize,
    pub skipped_draining: usize,
    pub delivered_peers: usize,
    pub failed: Vec<SwitcherPublishFailure>,
}

impl SwitcherPublishReport {
    /// 是否全部目标实例均已送达确认且无失败记录。
    pub fn is_all_delivered(&self) -> bool {
        self.delivered_instances == self.total_instances && self.failed.is_empty()
    }

    /// 是否存在推送失败的对端或实例。
    pub fn has_failures(&self) -> bool {
        !self.failed.is_empty()
    }
}

/// 判定 URL 主机是否为回环或未指定本地地址（`localhost`、`*.localhost`、`127.0.0.0/8`、`::1`、`0.0.0.0`、`::`）。
pub fn is_loopback_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some((_, rest)) = trimmed.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, right)| right);
    let host = if let Some(after_bracket) = host_port.strip_prefix('[') {
        after_bracket.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() || normalized == "localhost" || normalized.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = normalized.parse::<IpAddr>() {
        return ip.is_loopback() || ip.is_unspecified();
    }
    false
}

/// 判定 URL 是否为可用于生产跨站导航的公网 HTTPS 地址（禁非 HTTPS、禁控制字符、禁回环/未指定地址）。
pub fn is_public_https_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b.is_ascii_control()) {
        return false;
    }
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, right)| right);
    if host.is_empty() || host.contains(char::is_whitespace) {
        return false;
    }
    !is_loopback_url(trimmed)
}

/// 校验切换器/启动器目标 URL 安全性；严格生产模式下强制要求公网 HTTPS 且禁止回环地址。
pub fn is_safe_switcher_url(raw: &str, strict_production: bool) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b.is_ascii_control()) {
        return false;
    }
    if strict_production {
        return is_public_https_url(trimmed);
    }
    if !kxed_livecell::url::is_safe_href(trimmed) {
        return false;
    }
    trimmed.starts_with("https://") || trimmed.starts_with("http://") || trimmed.starts_with('/')
}

/// 根据 `AppConfig` 判断当前节点是否运行于严格生产环境（`app.url` 为公网 `https://` 非回环地址）。
pub fn is_strict_production_app(app: &kxed_core::crypto::AppConfig) -> bool {
    app.url().is_some_and(is_public_https_url)
}

/// 过滤不安全或生产回环条目，并按 `(order ASC, slug ASC)` 稳定排序。
pub fn filter_switcher_entries(
    entries: Vec<SwitcherAppEntry>,
    strict_production: bool,
) -> Vec<SwitcherAppEntry> {
    let mut filtered: Vec<SwitcherAppEntry> = entries
        .into_iter()
        .filter(|entry| {
            !entry.slug.trim().is_empty()
                && !entry.name.trim().is_empty()
                && is_safe_switcher_url(&entry.admin_url, strict_production)
        })
        .collect();
    filtered.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.slug.cmp(&b.slug)));
    filtered
}

/// 将过滤后的切换器清单应用到 [`FlyAccounts`]。
pub fn apply_switcher_entries(
    accounts: &FlyAccounts,
    entries: Vec<SwitcherAppEntry>,
    strict_production: bool,
) -> usize {
    let filtered = filter_switcher_entries(entries, strict_production);
    let count = filtered.len();
    let links: Vec<AppLink> = filtered
        .into_iter()
        .map(SwitcherAppEntry::into_app_link)
        .collect();
    accounts.set_registered_apps(links);
    count
}

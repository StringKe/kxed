use super::{BundleFormat, RuntimePlatformAsset};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 清单内嵌的 OTA 热更新包描述。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryManifestBundle {
    pub format: BundleFormat,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub build: u64,
    pub min_runtime: String,
    /// 签发该包的密钥标识，客户端据此对照吊销表的 `revoked_keys`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_key_id: Option<String>,
}

/// 清单内嵌的多语言发行说明索引（`notes.<locale>.md` 相对路径与 SHA-256）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryManifestNotesEntry {
    pub url: String,
    pub sha256: String,
}

/// 主清单内嵌的按需分包索引。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryManifestPack {
    pub manifest_url: String,
    pub url: String,
    pub version: String,
    pub build: u64,
    pub min_shell_build: u64,
    pub sha256: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
}

/// 独立分包清单（`packs/<pack-id>/pack.json` 或 `latest.json`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackManifest {
    pub id: String,
    pub version: String,
    pub build: u64,
    pub min_shell_build: u64,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub published_at: i64,
}

/// 渲染后的分包清单字节与可选 Ed25519 分离签名。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedPackManifest {
    pub manifest: PackManifest,
    pub json_bytes: Bytes,
    pub signature_base64: Option<String>,
}

/// 统一 `latest.json` 更新清单（兼容底座更新、OTA 热更新与按需分包索引）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryManifest {
    pub version: String,
    pub build: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub localized_notes: BTreeMap<String, DeliveryManifestNotesEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<DeliveryManifestBundle>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub platforms: BTreeMap<String, RuntimePlatformAsset>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub packs: BTreeMap<String, DeliveryManifestPack>,
    pub published_at: i64,
}

impl DeliveryManifest {
    /// 将当前清单的原生底座平台资产投影为 Tauri Updater 兼容 JSON 格式。
    /// 若无原生平台资产则直接返回 `None`。
    pub fn to_tauri_updater(&self, base_url: Option<&str>) -> Option<TauriUpdaterManifest> {
        if self.platforms.is_empty() {
            return None;
        }
        let mut tauri_platforms = BTreeMap::new();
        for (target, asset) in &self.platforms {
            let resolved_url = resolve_url(&asset.url, base_url);
            let signature = asset
                .signature
                .clone()
                .or_else(|| asset.sha256.clone())
                .unwrap_or_default();
            let entry = TauriUpdaterPlatform {
                signature,
                url: resolved_url,
            };
            tauri_platforms.insert(target.clone(), entry.clone());
            // Tauri Updater v1/v2 惯例同时兼容 darwin-* 与 macos-* 目标键。
            if target == "macos-aarch64" && !self.platforms.contains_key("darwin-aarch64") {
                tauri_platforms.insert("darwin-aarch64".to_owned(), entry);
            } else if target == "macos-x86_64" && !self.platforms.contains_key("darwin-x86_64") {
                tauri_platforms.insert("darwin-x86_64".to_owned(), entry);
            }
        }
        Some(TauriUpdaterManifest {
            version: self.version.clone(),
            notes: self.notes.clone(),
            pub_date: format_rfc3339_utc(self.published_at),
            platforms: tauri_platforms,
        })
    }
}

/// Tauri Updater 兼容平台条目。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TauriUpdaterPlatform {
    pub signature: String,
    pub url: String,
}

/// Tauri Updater 兼容 `tauri.json` 清单投影。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TauriUpdaterManifest {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub pub_date: String,
    pub platforms: BTreeMap<String, TauriUpdaterPlatform>,
}

/// 渲染后的清单字节与可选 Ed25519 分离签名（`latest.json` + `latest.json.sig`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedDeliveryManifest {
    pub manifest: DeliveryManifest,
    pub json_bytes: Bytes,
    pub signature_base64: Option<String>,
}

fn resolve_url(url: &str, base_url: Option<&str>) -> String {
    if url.contains("://") {
        return url.to_owned();
    }
    match base_url {
        Some(base) => {
            let trimmed_base = base.trim_end_matches('/');
            let trimmed_url = url.trim_start_matches('/');
            format!("{trimmed_base}/{trimmed_url}")
        }
        None => url.to_owned(),
    }
}

/// 将 Unix 毫秒时间戳格式化为 RFC 3339 UTC 字符串（无额外外部依赖）。
pub(crate) fn format_rfc3339_utc(unix_ms: i64) -> String {
    let secs = unix_ms.div_euclid(1000);
    let days_since_epoch = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;
    let (year, month, day) = civil_from_days(days_since_epoch);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant civil-from-days 算法（0000-03-01 基准转换）。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

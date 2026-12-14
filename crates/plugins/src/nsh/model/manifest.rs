use super::{NshPackageRecord, NshPlatformAsset};
use crate::delivery::{DeliveryManifest, RevocationList};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 签名吊销列表（与 `nsh revoke` / `updateRevocations` 语义对齐，`sequence` 严格单调递增防重放）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NshRevocationList {
    pub app_id: String,
    pub sequence: u64,
    #[serde(default)]
    pub revoked_keys: Vec<String>,
    #[serde(default)]
    pub revoked_packages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    pub updated_at_ms: i64,
}

impl NshRevocationList {
    /// 判断指定 `.nshpkg` 是否已被吊销（匹配包 SHA-256 或签发密钥 ID）。
    pub fn is_package_revoked(&self, pkg: &NshPackageRecord) -> bool {
        if self
            .revoked_packages
            .iter()
            .any(|sha| sha.eq_ignore_ascii_case(&pkg.sha256))
        {
            return true;
        }
        if let Some(key_id) = &pkg.release_key_id {
            if self
                .revoked_keys
                .iter()
                .any(|k| k.eq_ignore_ascii_case(key_id))
            {
                return true;
            }
        }
        false
    }
}

impl From<NshRevocationList> for RevocationList {
    fn from(r: NshRevocationList) -> Self {
        Self {
            app_id: r.app_id,
            sequence: r.sequence,
            revoked_keys: r.revoked_keys,
            revoked_packages: r.revoked_packages,
            revoked_packs: Vec::new(),
            signature: r.signature,
            updated_at_ms: r.updated_at_ms,
        }
    }
}

impl From<RevocationList> for NshRevocationList {
    fn from(r: RevocationList) -> Self {
        Self {
            app_id: r.app_id,
            sequence: r.sequence,
            revoked_keys: r.revoked_keys,
            revoked_packages: r.revoked_packages,
            signature: r.signature,
            updated_at_ms: r.updated_at_ms,
        }
    }
}

/// 清单内嵌的 OTA `.nshpkg` 包描述。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NshManifestPackage {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub build: u64,
    pub min_runtime: String,
}

/// 清单内嵌的多语言发行说明索引（`notes.<locale>.md` 相对路径与 SHA-256）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NshManifestNotesEntry {
    pub url: String,
    pub sha256: String,
}

/// NSH `latest.json` 更新清单（同时兼容 App Updates 与 OTA Updates）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NshManifest {
    pub version: String,
    pub build: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub localized_notes: BTreeMap<String, NshManifestNotesEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<NshManifestPackage>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub platforms: BTreeMap<String, NshPlatformAsset>,
    pub published_at: i64,
}

impl From<DeliveryManifest> for NshManifest {
    fn from(m: DeliveryManifest) -> Self {
        Self {
            version: m.version,
            build: m.build,
            notes: m.notes,
            localized_notes: m
                .localized_notes
                .into_iter()
                .map(|(k, v)| {
                    (
                        k,
                        NshManifestNotesEntry {
                            url: v.url,
                            sha256: v.sha256,
                        },
                    )
                })
                .collect(),
            package: m.package.map(|p| NshManifestPackage {
                url: p.url,
                sha256: p.sha256,
                size: p.size,
                build: p.build,
                min_runtime: p.min_runtime,
            }),
            platforms: m
                .platforms
                .into_iter()
                .map(|(k, v)| (k, v.into()))
                .collect(),
            published_at: m.published_at,
        }
    }
}

/// 渲染后的清单字节与可选 Ed25519 分离签名（`latest.json` + `latest.json.sig`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NshSignedManifest {
    pub manifest: NshManifest,
    pub json_bytes: Vec<u8>,
    pub signature_base64: Option<String>,
}

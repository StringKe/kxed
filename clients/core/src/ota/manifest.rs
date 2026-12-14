//! OTA 清单、资产指纹清单、`packs/<pack-id>` 清单、吊销列表与底座更新投影模型。

use crate::ota::crypto::{normalize_rel_path, OtaError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundlePackage {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub build: u64,
    pub min_runtime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_key_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchAsset {
    pub url: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformAsset {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub patches: BTreeMap<String, PatchAsset>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleManifest {
    pub version: String,
    pub build: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<BundlePackage>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub platforms: BTreeMap<String, PlatformAsset>,
    #[serde(default)]
    pub published_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TauriPlatformProjection {
    pub url: String,
    pub signature: String,
}

/// Tauri Updater 兼容 JSON 投影（对接服务端 `/_delivery` 投影接口）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeUpdateProjection {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pub_date: Option<String>,
    #[serde(default)]
    pub platforms: BTreeMap<String, TauriPlatformProjection>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetEntry {
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetManifest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<u64>,
    #[serde(default)]
    pub files: Vec<AssetEntry>,
}

impl AssetManifest {
    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, OtaError> {
        let mut parsed: AssetManifest = serde_json::from_slice(bytes)
            .map_err(|err| OtaError::InvalidInput(format!("invalid asset-manifest.json: {err}")))?;
        for entry in &mut parsed.files {
            entry.path = normalize_rel_path(&entry.path)?;
        }
        Ok(parsed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevocationList {
    pub app_id: String,
    pub sequence: u64,
    #[serde(default)]
    pub revoked_keys: Vec<String>,
    #[serde(default)]
    pub revoked_packages: Vec<String>,
    #[serde(default)]
    pub revoked_packs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    #[serde(default)]
    pub updated_at_ms: i64,
}

impl RevocationList {
    pub fn is_package_revoked(&self, sha256: &str, key_id: Option<&str>) -> bool {
        if self
            .revoked_packages
            .iter()
            .any(|rev| rev.eq_ignore_ascii_case(sha256))
        {
            return true;
        }
        if let Some(kid) = key_id {
            if self
                .revoked_keys
                .iter()
                .any(|rev| rev.eq_ignore_ascii_case(kid))
            {
                return true;
            }
        }
        false
    }

    pub fn is_pack_revoked(&self, pack_id: &str, sha256: &str) -> bool {
        self.revoked_packs.iter().any(|id| id == pack_id) || self.is_package_revoked(sha256, None)
    }

    /// 供签名/验签使用的规范字节串（排除 `signature` 字段本身）。
    pub fn signing_payload(&self) -> Result<Vec<u8>, OtaError> {
        let mut clone = self.clone();
        clone.signature = None;
        serde_json::to_vec(&clone)
            .map_err(|err| OtaError::InvalidInput(format!("serialize revocation: {err}")))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackManifest {
    pub id: String,
    pub version: String,
    pub min_shell_build: u64,
    pub sha256: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub connect_src: Vec<String>,
    #[serde(default)]
    pub assets: Vec<AssetEntry>,
}

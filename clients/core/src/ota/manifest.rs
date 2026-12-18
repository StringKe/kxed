//! OTA 清单、资产指纹清单、`packs/<pack-id>` 清单、吊销列表与底座更新投影模型。

use crate::ota::crypto::{normalize_rel_path, verify_ed25519_signature, OtaError};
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

/// 服务端 `revocations.json` 的线格式（snake_case）。只从验过签的原始字节解析，见 [`SignedRevocations`]。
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
    #[serde(default)]
    pub updated_at_ms: i64,
}

/// `revocations.json` 响应体原始字节与 `revocations.json.sig` 的内容。
/// 吊销状态只能由这对字节改变：重新序列化的结构体与服务端字节不一定一致，签名必须对收到的字节验证。
#[derive(Clone, Copy, Debug)]
pub struct SignedRevocations<'a> {
    pub bytes: &'a [u8],
    pub signature_base64: &'a str,
}

impl SignedRevocations<'_> {
    /// 先对原始字节验签，再从同一份字节解析。
    pub fn verify(&self, public_key_base64: &str) -> Result<RevocationList, OtaError> {
        verify_ed25519_signature(public_key_base64, self.bytes, self.signature_base64)?;
        serde_json::from_slice(self.bytes)
            .map_err(|err| OtaError::InvalidInput(format!("invalid revocations.json: {err}")))
    }
}

/// 应用吊销表的结果。`list` 为 `None` 表示服务端尚未发布吊销表。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppliedRevocations {
    pub list: Option<RevocationList>,
    pub rolled_back: bool,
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

    /// 与服务端 `is_pack_revoked` 一致：`revoked_packs` 按分包 id 或摘要匹配，另查整包摘要与签发密钥。
    pub fn is_pack_revoked(&self, pack_id: &str, sha256: &str, key_id: Option<&str>) -> bool {
        self.revoked_packs
            .iter()
            .any(|item| item == pack_id || item.eq_ignore_ascii_case(sha256))
            || self.is_package_revoked(sha256, key_id)
    }
}

/// 服务端 `packs/<pack-id>/pack.json` 的线格式（camelCase）。只从验过签的原始字节解析。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackManifest {
    pub id: String,
    pub version: String,
    pub min_shell_build: u64,
    pub sha256: String,
    #[serde(default, rename = "size")]
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub connect_src: Vec<String>,
    #[serde(default)]
    pub assets: Vec<AssetEntry>,
}

mod manifest;

pub use manifest::{
    NshManifest, NshManifestNotesEntry, NshManifestPackage, NshRevocationList, NshSignedManifest,
};

use crate::delivery::{
    BundleFormat, BundleRelease, NewBundleRelease, NewRuntimeRelease, RuntimePatchAsset,
    RuntimePlatformAsset, RuntimeRelease,
};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Native Shell 目标平台枚举。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum NshPlatform {
    MacOs,
    Linux,
    Windows,
    Ios,
    Android,
    Web,
}

impl NshPlatform {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MacOs => "macos",
            Self::Linux => "linux",
            Self::Windows => "windows",
            Self::Ios => "ios",
            Self::Android => "android",
            Self::Web => "web",
        }
    }
}

/// 单个 `.nshpkg` 签名包发布记录（用于 OTA 更新与动态界面下发）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NshPackageRecord {
    /// 雪花主键（JSON 一律字符串序列化防浏览器 53 位精度丢失）。
    #[serde(with = "kxed_utils::id::serde_string")]
    pub id: i64,
    pub app_id: String,
    pub channel: String,
    pub version: String,
    pub build: u64,
    pub min_runtime: String,
    /// 整个 `.nshpkg` 文件的小写 SHA-256 十六进制摘要（也是吊销标识）。
    pub sha256: String,
    pub size_bytes: u64,
    pub file_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// 多语言发行说明（BCP 47 locale -> Markdown 正文），伴随 `latest.json` 以 `notes.<locale>.md` 下发。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub localized_notes: BTreeMap<String, String>,
    pub created_at_ms: i64,
}

impl From<BundleRelease> for NshPackageRecord {
    fn from(b: BundleRelease) -> Self {
        Self {
            id: b.id,
            app_id: b.app_id,
            channel: b.channel,
            version: b.version,
            build: b.build,
            min_runtime: b.min_runtime,
            sha256: b.sha256,
            size_bytes: b.size_bytes,
            file_name: b.file_name,
            release_key_id: b.release_key_id,
            notes: b.notes,
            localized_notes: b.localized_notes,
            created_at_ms: b.created_at_ms,
        }
    }
}

impl From<NshPackageRecord> for BundleRelease {
    fn from(p: NshPackageRecord) -> Self {
        Self {
            id: p.id,
            app_id: p.app_id,
            channel: p.channel,
            bundle_format: BundleFormat::NshPackage,
            version: p.version,
            build: p.build,
            min_runtime: p.min_runtime,
            sha256: p.sha256,
            size_bytes: p.size_bytes,
            file_name: p.file_name,
            release_key_id: p.release_key_id,
            notes: p.notes,
            localized_notes: p.localized_notes,
            created_at_ms: p.created_at_ms,
        }
    }
}

/// 发布新 `.nshpkg` 包的入参（由服务端校验并生成雪花 ID 与 SHA-256）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewNshPackage {
    pub app_id: String,
    pub channel: String,
    pub version: String,
    pub build: u64,
    pub min_runtime: String,
    pub file_name: String,
    pub release_key_id: Option<String>,
    pub notes: Option<String>,
    pub localized_notes: BTreeMap<String, String>,
    pub bytes: Vec<u8>,
}

impl From<NewNshPackage> for NewBundleRelease {
    fn from(p: NewNshPackage) -> Self {
        Self {
            app_id: p.app_id,
            channel: p.channel,
            bundle_format: BundleFormat::NshPackage,
            version: p.version,
            build: p.build,
            min_runtime: p.min_runtime,
            file_name: p.file_name,
            release_key_id: p.release_key_id,
            notes: p.notes,
            localized_notes: p.localized_notes,
            bytes: Bytes::from(p.bytes),
        }
    }
}

/// 单个原生安装包平台资产（用于 App Updates）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NshPlatformAsset {
    /// 相对清单或同源下载 URL（或 iOS/Android 商店链接）。
    pub url: String,
    /// 归档文件 SHA-256 十六进制摘要（纯商店外链可省略）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// 可选增量 zstd 补丁映射：`from_version -> { url, sha256, size_bytes }`。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub patches: BTreeMap<String, NshPatchAsset>,
}

impl From<NshPlatformAsset> for RuntimePlatformAsset {
    fn from(a: NshPlatformAsset) -> Self {
        Self {
            url: a.url,
            sha256: a.sha256,
            size_bytes: a.size_bytes,
            signature: None,
            patches: a.patches,
        }
    }
}

impl From<RuntimePlatformAsset> for NshPlatformAsset {
    fn from(a: RuntimePlatformAsset) -> Self {
        Self {
            url: a.url,
            sha256: a.sha256,
            size_bytes: a.size_bytes,
            patches: a.patches,
        }
    }
}

/// 从旧版本升级到当前版本的 zstd 差分补丁资产。
pub type NshPatchAsset = RuntimePatchAsset;

/// 原生 App 整包发布记录（对应 `nsh package` + `nsh update-manifest`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NshAppRelease {
    #[serde(with = "kxed_utils::id::serde_string")]
    pub id: i64,
    pub app_id: String,
    pub channel: String,
    pub version: String,
    pub build: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub localized_notes: BTreeMap<String, String>,
    /// 平台目标键（如 `macos-aarch64`、`windows-x86_64`、`linux-x86_64`、`ios`、`android`）-> 资产描述。
    #[serde(default)]
    pub platforms: BTreeMap<String, NshPlatformAsset>,
    pub created_at_ms: i64,
}

impl From<RuntimeRelease> for NshAppRelease {
    fn from(r: RuntimeRelease) -> Self {
        Self {
            id: r.id,
            app_id: r.app_id,
            channel: r.channel,
            version: r.version,
            build: r.build,
            notes: r.notes,
            localized_notes: r.localized_notes,
            platforms: r
                .platforms
                .into_iter()
                .map(|(k, v)| (k, v.into()))
                .collect(),
            created_at_ms: r.created_at_ms,
        }
    }
}

impl From<NshAppRelease> for RuntimeRelease {
    fn from(r: NshAppRelease) -> Self {
        Self {
            id: r.id,
            app_id: r.app_id,
            channel: r.channel,
            version: r.version,
            build: r.build,
            notes: r.notes,
            localized_notes: r.localized_notes,
            platforms: r
                .platforms
                .into_iter()
                .map(|(k, v)| (k, v.into()))
                .collect(),
            created_at_ms: r.created_at_ms,
        }
    }
}

/// 发布新原生 App 版本的入参。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewNshAppRelease {
    pub app_id: String,
    pub channel: String,
    pub version: String,
    pub build: u64,
    pub notes: Option<String>,
    pub localized_notes: BTreeMap<String, String>,
    pub platforms: BTreeMap<String, NshPlatformAsset>,
}

impl From<NewNshAppRelease> for NewRuntimeRelease {
    fn from(r: NewNshAppRelease) -> Self {
        Self {
            app_id: r.app_id,
            channel: r.channel,
            version: r.version,
            build: r.build,
            notes: r.notes,
            localized_notes: r.localized_notes,
            platforms: r
                .platforms
                .into_iter()
                .map(|(k, v)| (k, v.into()))
                .collect(),
        }
    }
}

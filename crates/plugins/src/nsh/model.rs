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

/// 从旧版本升级到当前版本的 zstd 差分补丁资产。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NshPatchAsset {
    pub url: String,
    pub sha256: String,
    pub size_bytes: u64,
}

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

/// 渲染后的清单字节与可选 Ed25519 分离签名（`latest.json` + `latest.json.sig`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NshSignedManifest {
    pub manifest: NshManifest,
    pub json_bytes: Vec<u8>,
    pub signature_base64: Option<String>,
}

mod manifest;
mod sparkle;

pub use manifest::{
    DeliveryManifest, DeliveryManifestBundle, DeliveryManifestNotesEntry, DeliveryManifestPack,
    PackManifest, SignedDeliveryManifest, SignedPackManifest, TauriUpdaterManifest,
    TauriUpdaterPlatform,
};
pub use sparkle::SparkleAppcastOptions;

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 热更新包格式：WebView 家族共享的 `WebBundle` 与 Native Shell 专属 `NshPackage`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BundleFormat {
    /// Tauri / CapacitorJS / 自研跨平台 WebView 共享的签名 WebBundle 热更新包。
    WebBundle,
    /// Native Shell 专属 `.nshpkg` 热更新包。
    NshPackage,
}

impl BundleFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WebBundle => "web_bundle",
            Self::NshPackage => "nsh_package",
        }
    }

    pub fn from_str_name(value: &str) -> Option<Self> {
        match value {
            "web_bundle" | "WebBundle" => Some(Self::WebBundle),
            "nsh_package" | "NshPackage" => Some(Self::NshPackage),
            _ => None,
        }
    }
}

/// 单个签名热更新包发布记录（支持 `WebBundle` 与 `.nshpkg`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleRelease {
    /// 雪花主键（JSON 一律字符串序列化防浏览器 53 位精度丢失）。
    #[serde(with = "kxed_utils::id::serde_string")]
    pub id: i64,
    pub app_id: String,
    pub channel: String,
    pub bundle_format: BundleFormat,
    pub version: String,
    pub build: u64,
    pub min_runtime: String,
    /// 整个热更新归档文件的小写 SHA-256 十六进制摘要（也是吊销标识）。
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

/// 发布新热更新包的入参（由服务端校验并生成雪花 ID 与 SHA-256）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewBundleRelease {
    pub app_id: String,
    pub channel: String,
    pub bundle_format: BundleFormat,
    pub version: String,
    pub build: u64,
    pub min_runtime: String,
    pub file_name: String,
    pub release_key_id: Option<String>,
    pub notes: Option<String>,
    pub localized_notes: BTreeMap<String, String>,
    pub bytes: Bytes,
}

/// 单个原生底座平台资产（用于底座 Runtime 更新）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimePlatformAsset {
    /// 相对清单或同源下载 URL（或 iOS/Android 商店链接）。
    pub url: String,
    /// 归档文件 SHA-256 十六进制摘要（纯商店外链可省略）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// 可选平台安装包签名（如 Tauri Updater minisign 签名）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// 可选增量 zstd 补丁映射：`from_version -> { url, sha256, size_bytes }`。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub patches: BTreeMap<String, RuntimePatchAsset>,
}

/// 从旧版本升级到当前版本的 zstd 差分补丁资产。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimePatchAsset {
    pub url: String,
    pub sha256: String,
    pub size_bytes: u64,
}

/// 原生底座整包发布记录（开放平台目标键：`macos-aarch64`、`macos-x86_64`、`windows-x86_64`、`linux-x86_64`、`ios`、`android` 等）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeRelease {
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
    pub platforms: BTreeMap<String, RuntimePlatformAsset>,
    pub created_at_ms: i64,
}

/// 发布新原生底座版本的入参。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewRuntimeRelease {
    pub app_id: String,
    pub channel: String,
    pub version: String,
    pub build: u64,
    pub notes: Option<String>,
    pub localized_notes: BTreeMap<String, String>,
    pub platforms: BTreeMap<String, RuntimePlatformAsset>,
}

/// 通用按需大资源分包与子应用包发布记录（`packs/<pack-id>`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackRelease {
    #[serde(with = "kxed_utils::id::serde_string")]
    pub id: i64,
    pub app_id: String,
    pub channel: String,
    pub pack_id: String,
    pub version: String,
    pub build: u64,
    /// 依赖的主代码壳最低构建号。
    pub min_shell_build: u64,
    pub sha256: String,
    pub size_bytes: u64,
    pub file_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_key_id: Option<String>,
    /// 可选子应用/小游戏入口相对路径（如 `"index.html"`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// 可选子应用 Capability ACL 权限白名单（如 `["auth.profile_readonly", "storage.scoped"]`）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub created_at_ms: i64,
}

/// 发布新按需分包/子应用包的入参。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPackRelease {
    pub app_id: String,
    pub channel: String,
    pub pack_id: String,
    pub version: String,
    pub build: u64,
    pub min_shell_build: u64,
    pub file_name: String,
    pub release_key_id: Option<String>,
    pub entry: Option<String>,
    pub permissions: Vec<String>,
    pub notes: Option<String>,
    pub bytes: Bytes,
}

/// 签名吊销列表（`sequence` 严格单调递增防重放，支持主包、分包与签名密钥吊销）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevocationList {
    pub app_id: String,
    pub sequence: u64,
    #[serde(default)]
    pub revoked_keys: Vec<String>,
    #[serde(default)]
    pub revoked_packages: Vec<String>,
    /// 已吊销分包标识或 SHA-256（支持按 `<pack-id>` 或分包 `<sha256>` 吊销）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revoked_packs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    pub updated_at_ms: i64,
}

impl RevocationList {
    /// 判断指定签发密钥 ID 是否已被吊销。
    pub fn is_key_revoked(&self, key_id: &str) -> bool {
        self.revoked_keys
            .iter()
            .any(|k| k.eq_ignore_ascii_case(key_id))
    }

    /// 判断指定热更新包是否已被吊销（匹配包 SHA-256 或签发密钥 ID）。
    pub fn is_bundle_revoked(&self, bundle: &BundleRelease) -> bool {
        if self
            .revoked_packages
            .iter()
            .any(|sha| sha.eq_ignore_ascii_case(&bundle.sha256))
        {
            return true;
        }
        if let Some(key_id) = &bundle.release_key_id {
            if self.is_key_revoked(key_id) {
                return true;
            }
        }
        false
    }

    /// 判断指定按需分包或子应用包是否已被吊销（匹配 `pack_id`、`sha256`、`revoked_packages` 或签发密钥 ID）。
    pub fn is_pack_revoked(&self, pack: &PackRelease) -> bool {
        if self
            .revoked_packages
            .iter()
            .any(|sha| sha.eq_ignore_ascii_case(&pack.sha256))
        {
            return true;
        }
        if self
            .revoked_packs
            .iter()
            .any(|item| item == &pack.pack_id || item.eq_ignore_ascii_case(&pack.sha256))
        {
            return true;
        }
        if let Some(key_id) = &pack.release_key_id {
            if self.is_key_revoked(key_id) {
                return true;
            }
        }
        false
    }
}

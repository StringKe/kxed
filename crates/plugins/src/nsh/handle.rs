use crate::nsh::crypto::{
    sha256_hex, validate_app_id, validate_asset_file_name, validate_channel, NshSigningKey,
};
use crate::nsh::{
    NewNshAppRelease, NewNshPackage, NshAppRelease, NshError, NshManifest, NshManifestNotesEntry,
    NshManifestPackage, NshPackageRecord, NshRevocationList, NshSignedManifest, NshStore,
};
use kxed_core::{AppCtx, AppErr};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Native Shell 服务端运行期句柄，经 `ctx.nsh()?` 获取。
/// 提供 `.nshpkg` 发布、App 整包发布、签名吊销列表维护、同源资产上传与签名清单生成能力。
#[derive(Clone)]
pub struct NshHandle {
    store: Arc<dyn NshStore>,
    signing_key: Option<NshSigningKey>,
    prefix: String,
}

impl NshHandle {
    pub fn new(
        store: Arc<dyn NshStore>,
        signing_key: Option<NshSigningKey>,
        prefix: impl Into<String>,
    ) -> Self {
        Self {
            store,
            signing_key,
            prefix: prefix.into(),
        }
    }

    /// 返回当前挂载的 HTTP 前缀（默认 `"/_nsh"`）。
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// 返回底层存储接口引用。
    pub fn store(&self) -> &Arc<dyn NshStore> {
        &self.store
    }

    /// 返回当前已配置的 Ed25519 公钥（Base64，可写入 `nsh.json` 的 `updater.publicKey`）。
    pub fn public_key_base64(&self) -> Option<String> {
        self.signing_key
            .as_ref()
            .map(NshSigningKey::public_key_base64)
    }

    /// 发布新的 `.nshpkg` 签名包：校验 `app_id`/`channel`/`file_name`、计算 SHA-256、强制 `build` 严格递增并存入同源资产。
    pub async fn publish_package(
        &self,
        input: NewNshPackage,
    ) -> Result<NshPackageRecord, NshError> {
        validate_app_id(&input.app_id)?;
        validate_channel(&input.channel)?;
        validate_asset_file_name(&input.file_name)?;
        if input.bytes.is_empty() {
            return Err(NshError::InvalidInput(
                "nshpkg payload must not be empty".to_owned(),
            ));
        }
        let sha256 = sha256_hex(&input.bytes);
        let size_bytes = u64::try_from(input.bytes.len()).unwrap_or(u64::MAX);
        let record = NshPackageRecord {
            id: kxed_utils::id::next_id_i64(),
            app_id: input.app_id.clone(),
            channel: input.channel.clone(),
            version: input.version,
            build: input.build,
            min_runtime: input.min_runtime,
            sha256,
            size_bytes,
            file_name: input.file_name.clone(),
            release_key_id: input.release_key_id,
            notes: input.notes,
            localized_notes: input.localized_notes,
            created_at_ms: now_unix_ms(),
        };
        self.store
            .put_asset_blob(&input.app_id, &input.channel, &input.file_name, input.bytes)
            .await?;
        self.store.put_package(record.clone()).await?;
        Ok(record)
    }

    /// 发布新的原生 App 整包版本（对应 `nsh package` + `nsh update-manifest`）。
    pub async fn publish_app_release(
        &self,
        input: NewNshAppRelease,
    ) -> Result<NshAppRelease, NshError> {
        validate_app_id(&input.app_id)?;
        validate_channel(&input.channel)?;
        let release = NshAppRelease {
            id: kxed_utils::id::next_id_i64(),
            app_id: input.app_id,
            channel: input.channel,
            version: input.version,
            build: input.build,
            notes: input.notes,
            localized_notes: input.localized_notes,
            platforms: input.platforms,
            created_at_ms: now_unix_ms(),
        };
        self.store.put_app_release(release.clone()).await?;
        Ok(release)
    }

    /// 上传原生 App 归档或 zstd 差分补丁至同源资产目录，返回 SHA-256 十六进制摘要。
    pub async fn upload_asset(
        &self,
        app_id: &str,
        channel: &str,
        file_name: &str,
        bytes: Vec<u8>,
    ) -> Result<String, NshError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        validate_asset_file_name(file_name)?;
        let digest = sha256_hex(&bytes);
        self.store
            .put_asset_blob(app_id, channel, file_name, bytes)
            .await?;
        Ok(digest)
    }

    /// 读取同源资产字节。
    pub async fn get_asset(
        &self,
        app_id: &str,
        channel: &str,
        file_name: &str,
    ) -> Result<Option<Vec<u8>>, NshError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        validate_asset_file_name(file_name)?;
        self.store.get_asset_blob(app_id, channel, file_name).await
    }

    /// 发布或更新吊销列表（`sequence` 严格单调递增，防止旧列表重放恢复已吊销包或密钥）。
    pub async fn publish_revocation_list(
        &self,
        list: NshRevocationList,
    ) -> Result<NshRevocationList, NshError> {
        validate_app_id(&list.app_id)?;
        self.store.put_revocation_list(list.clone()).await?;
        Ok(list)
    }

    /// 读取指定应用的最新吊销列表。
    pub async fn latest_revocation_list(
        &self,
        app_id: &str,
    ) -> Result<Option<NshRevocationList>, NshError> {
        validate_app_id(app_id)?;
        self.store.latest_revocation_list(app_id).await
    }

    /// 读取指定应用与渠道最新且未被吊销的 `.nshpkg` 包。
    pub async fn latest_active_package(
        &self,
        app_id: &str,
        channel: &str,
    ) -> Result<Option<NshPackageRecord>, NshError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        let revocations = self.store.latest_revocation_list(app_id).await?;
        let history = self.store.list_packages(app_id, channel, 32).await?;
        for pkg in history {
            if let Some(ref rev) = revocations {
                if rev.is_package_revoked(&pkg) {
                    continue;
                }
            }
            return Ok(Some(pkg));
        }
        Ok(None)
    }

    /// 组装并签名 `latest.json` 清单（自动合并当前渠道的 App 整包发布与最新未吊销 OTA `.nshpkg`）。
    pub async fn build_signed_manifest(
        &self,
        app_id: &str,
        channel: &str,
    ) -> Result<Option<NshSignedManifest>, NshError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        let pkg = self.latest_active_package(app_id, channel).await?;
        let release = self.store.latest_app_release(app_id, channel).await?;
        if pkg.is_none() && release.is_none() {
            return Ok(None);
        }

        let (version, build, notes, raw_localized, published_at, platforms) = match (&release, &pkg)
        {
            (Some(rel), Some(p)) if p.build >= rel.build => (
                p.version.clone(),
                p.build,
                p.notes.clone().or_else(|| rel.notes.clone()),
                if !p.localized_notes.is_empty() {
                    &p.localized_notes
                } else {
                    &rel.localized_notes
                },
                p.created_at_ms,
                rel.platforms.clone(),
            ),
            (Some(rel), _) => (
                rel.version.clone(),
                rel.build,
                rel.notes.clone(),
                &rel.localized_notes,
                rel.created_at_ms,
                rel.platforms.clone(),
            ),
            (None, Some(p)) => (
                p.version.clone(),
                p.build,
                p.notes.clone(),
                &p.localized_notes,
                p.created_at_ms,
                BTreeMap::new(),
            ),
            (None, None) => unreachable!(),
        };

        let mut localized_notes = BTreeMap::new();
        for (locale, content) in raw_localized {
            localized_notes.insert(
                locale.clone(),
                NshManifestNotesEntry {
                    url: format!("notes.{locale}.md"),
                    sha256: sha256_hex(content.as_bytes()),
                },
            );
        }

        let package = pkg.map(|p| NshManifestPackage {
            url: format!("assets/{}", p.file_name),
            sha256: p.sha256,
            size: p.size_bytes,
            build: p.build,
            min_runtime: p.min_runtime,
        });

        let manifest = NshManifest {
            version,
            build,
            notes,
            localized_notes,
            package,
            platforms,
            published_at,
        };
        let json_bytes = serde_json::to_vec(&manifest)
            .map_err(|err| NshError::Store(format!("serialize NSH manifest: {err}")))?;
        let signature_base64 = self
            .signing_key
            .as_ref()
            .map(|key| key.sign_base64(&json_bytes));
        Ok(Some(NshSignedManifest {
            manifest,
            json_bytes,
            signature_base64,
        }))
    }

    /// 读取指定渠道的某语言发行说明 Markdown（供 `notes.<locale>.md` 端点返回）。
    pub async fn localized_notes(
        &self,
        app_id: &str,
        channel: &str,
        locale: &str,
    ) -> Result<Option<String>, NshError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        if let Some(pkg) = self.latest_active_package(app_id, channel).await? {
            if let Some(text) = pkg.localized_notes.get(locale) {
                return Ok(Some(text.clone()));
            }
        }
        if let Some(rel) = self.store.latest_app_release(app_id, channel).await? {
            if let Some(text) = rel.localized_notes.get(locale) {
                return Ok(Some(text.clone()));
            }
        }
        Ok(None)
    }
}

/// 在 `AppCtx` 上获取 [`NshHandle`] 的扩展 trait。
pub trait AppCtxNsh {
    fn nsh(&self) -> Result<Arc<NshHandle>, AppErr>;
}

impl AppCtxNsh for AppCtx {
    fn nsh(&self) -> Result<Arc<NshHandle>, AppErr> {
        self.require_state::<NshHandle>()
    }
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

mod assemble;
mod assets;
mod manifest;
mod sparkle;

use self::manifest::{CachedManifest, CachedPackManifest};
use crate::delivery::crypto::{
    DeliverySigningKey, sha256_hex, validate_app_id, validate_asset_file_name, validate_asset_url,
    validate_channel, validate_entry_path, validate_pack_id, validate_permission,
    validate_platform_target,
};
use crate::delivery::events::{DeliveryEvent, DeliveryEventEmitter, DeliveryEventListener};
use crate::delivery::{
    BundleRelease, DeliveryError, DeliveryStore, NewBundleRelease, NewPackRelease,
    NewRuntimeRelease, PackRelease, RuntimeRelease,
};
use kxed_core::{AppCtx, AppErr};
use kxed_utils::time::now_unix_ms_i64;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

type ManifestCache = Arc<RwLock<HashMap<(String, String), CachedManifest>>>;
type PackManifestCache = Arc<RwLock<HashMap<(String, String, String), CachedPackManifest>>>;

/// 通用交付与吊销控制面服务端运行期句柄，经 `ctx.delivery()?` 获取。
/// 提供热更包、原生底座、按需分包、吊销列表维护与 Ed25519 签名清单生成能力。
#[derive(Clone)]
pub struct DeliveryHandle {
    pub(super) store: Arc<dyn DeliveryStore>,
    pub(super) signing_key: Option<DeliverySigningKey>,
    pub(super) prefix: String,
    pub(super) public_base_url: Option<String>,
    manifest_cache: ManifestCache,
    pack_cache: PackManifestCache,
    pub(super) events: DeliveryEventEmitter,
}

impl DeliveryHandle {
    pub fn new(
        store: Arc<dyn DeliveryStore>,
        signing_key: Option<DeliverySigningKey>,
        prefix: impl Into<String>,
    ) -> Self {
        Self {
            store,
            signing_key,
            prefix: prefix.into(),
            public_base_url: None,
            manifest_cache: Arc::new(RwLock::new(HashMap::new())),
            pack_cache: Arc::new(RwLock::new(HashMap::new())),
            events: DeliveryEventEmitter::new(),
        }
    }

    /// 绑定自定义脱敏事件发射器。
    #[must_use]
    pub fn with_event_emitter(mut self, emitter: DeliveryEventEmitter) -> Self {
        self.events = emitter;
        self
    }

    /// 登记脱敏事件同步回调。
    pub fn on_event(&self, listener: DeliveryEventListener) {
        self.events.add_listener(listener);
    }

    /// 订阅脱敏事件广播流。
    pub fn subscribe_events(&self) -> tokio::sync::broadcast::Receiver<DeliveryEvent> {
        self.events.subscribe()
    }

    /// 配置对外公共基础 URL（用于 Tauri Updater 投影将相对资产路径解析为绝对 URL）。
    #[must_use]
    pub fn with_public_base_url(mut self, base_url: Option<String>) -> Self {
        self.public_base_url = base_url;
        self
    }

    /// 返回当前挂载的 HTTP 前缀（默认 `"/_delivery"`）。
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// 返回配置的对外公共基础 URL。
    pub fn public_base_url(&self) -> Option<&str> {
        self.public_base_url.as_deref()
    }

    /// 返回底层存储接口引用。
    pub fn store(&self) -> &Arc<dyn DeliveryStore> {
        &self.store
    }

    /// 返回当前已配置的 Ed25519 公钥（Base64）。
    pub fn public_key_base64(&self) -> Option<String> {
        self.signing_key
            .as_ref()
            .map(DeliverySigningKey::public_key_base64)
    }

    /// 对任意字节载荷进行 Ed25519 签名（未配置密钥时返回 `None`）。
    pub fn sign_payload_base64(&self, payload: &[u8]) -> Option<String> {
        self.signing_key
            .as_ref()
            .map(|key| key.sign_base64(payload))
    }

    /// 发布新的签名热更新包（`WebBundle` 或 `.nshpkg`）：校验参数、先验防回滚再存同源资产。
    pub async fn publish_bundle(
        &self,
        input: NewBundleRelease,
    ) -> Result<BundleRelease, DeliveryError> {
        let started = Instant::now();
        validate_app_id(&input.app_id)?;
        validate_channel(&input.channel)?;
        validate_asset_file_name(&input.file_name)?;
        if input.bytes.is_empty() {
            return Err(DeliveryError::InvalidInput(
                "bundle payload must not be empty".to_owned(),
            ));
        }
        if let Some(latest) = self
            .store
            .latest_bundle(&input.app_id, &input.channel)
            .await?
        {
            if input.build <= latest.build {
                return Err(DeliveryError::RollbackRejected {
                    app_id: input.app_id,
                    channel: input.channel,
                    attempted: input.build,
                    latest: latest.build,
                });
            }
        }
        let sha256 = sha256_hex(&input.bytes);
        let size_bytes = u64::try_from(input.bytes.len()).unwrap_or(u64::MAX);
        let record = BundleRelease {
            id: kxed_utils::id::next_id_i64(),
            app_id: input.app_id.clone(),
            channel: input.channel.clone(),
            bundle_format: input.bundle_format,
            version: input.version,
            build: input.build,
            min_runtime: input.min_runtime,
            sha256,
            size_bytes,
            file_name: input.file_name.clone(),
            release_key_id: input.release_key_id,
            notes: input.notes,
            localized_notes: input.localized_notes,
            created_at_ms: now_unix_ms_i64(),
        };
        self.store
            .put_asset_blob(&input.app_id, &input.channel, &input.file_name, input.bytes)
            .await?;
        self.store.put_bundle(record.clone()).await?;
        self.invalidate_channel_cache(&record.app_id, &record.channel);
        crate::delivery::trace::record_op(
            "publish_bundle",
            &record.app_id,
            &record.channel,
            started,
            false,
        );
        self.events.emit(DeliveryEvent::bundle_published(
            record.app_id.clone(),
            record.channel.clone(),
            record.version.clone(),
            record.build,
            &record.sha256,
            record.size_bytes,
            record.created_at_ms,
        ));
        Ok(record)
    }

    /// 发布新的原生底座整包版本（开放平台目标键校验：`macos-aarch64`、`macos-x86_64`、`windows-x86_64`、`linux-x86_64`、`ios`、`android` 等）。
    pub async fn publish_runtime_release(
        &self,
        input: NewRuntimeRelease,
    ) -> Result<RuntimeRelease, DeliveryError> {
        let started = Instant::now();
        validate_app_id(&input.app_id)?;
        validate_channel(&input.channel)?;
        for (target, asset) in &input.platforms {
            validate_platform_target(target)?;
            validate_asset_url(&asset.url, "platform asset url")?;
            for (from_ver, patch) in &asset.patches {
                if from_ver.trim().is_empty() {
                    return Err(DeliveryError::InvalidInput(
                        "patch source version must not be empty".to_owned(),
                    ));
                }
                validate_asset_url(&patch.url, "patch asset url")?;
            }
        }
        let release = RuntimeRelease {
            id: kxed_utils::id::next_id_i64(),
            app_id: input.app_id,
            channel: input.channel,
            version: input.version,
            build: input.build,
            notes: input.notes,
            localized_notes: input.localized_notes,
            platforms: input.platforms,
            created_at_ms: now_unix_ms_i64(),
        };
        self.store.put_runtime_release(release.clone()).await?;
        self.invalidate_channel_cache(&release.app_id, &release.channel);
        crate::delivery::trace::record_op(
            "publish_runtime",
            &release.app_id,
            &release.channel,
            started,
            false,
        );
        self.events.emit(DeliveryEvent::runtime_published(
            release.app_id.clone(),
            release.channel.clone(),
            release.version.clone(),
            release.build,
            release.created_at_ms,
        ));
        Ok(release)
    }

    /// 发布新的按需大资源分包或子应用包（`packs/<pack-id>`），含 `min_shell_build`、可选 `entry` 与 `permissions` ACL。
    pub async fn publish_pack(&self, input: NewPackRelease) -> Result<PackRelease, DeliveryError> {
        let started = Instant::now();
        validate_app_id(&input.app_id)?;
        validate_channel(&input.channel)?;
        validate_pack_id(&input.pack_id)?;
        validate_asset_file_name(&input.file_name)?;
        if let Some(entry) = &input.entry {
            validate_entry_path(entry)?;
        }
        for perm in &input.permissions {
            validate_permission(perm)?;
        }
        if input.bytes.is_empty() {
            return Err(DeliveryError::InvalidInput(
                "pack payload must not be empty".to_owned(),
            ));
        }
        if let Some(latest) = self
            .store
            .latest_pack(&input.app_id, &input.channel, &input.pack_id)
            .await?
        {
            if input.build <= latest.build {
                return Err(DeliveryError::RollbackRejected {
                    app_id: input.app_id,
                    channel: format!("{}/packs/{}", input.channel, input.pack_id),
                    attempted: input.build,
                    latest: latest.build,
                });
            }
        }
        let sha256 = sha256_hex(&input.bytes);
        let size_bytes = u64::try_from(input.bytes.len()).unwrap_or(u64::MAX);
        let record = PackRelease {
            id: kxed_utils::id::next_id_i64(),
            app_id: input.app_id.clone(),
            channel: input.channel.clone(),
            pack_id: input.pack_id.clone(),
            version: input.version,
            build: input.build,
            min_shell_build: input.min_shell_build,
            sha256,
            size_bytes,
            file_name: input.file_name.clone(),
            release_key_id: input.release_key_id,
            entry: input.entry,
            permissions: input.permissions,
            notes: input.notes,
            created_at_ms: now_unix_ms_i64(),
        };
        self.store
            .put_pack_blob(
                &input.app_id,
                &input.channel,
                &input.pack_id,
                &input.file_name,
                input.bytes,
            )
            .await?;
        self.store.put_pack(record.clone()).await?;
        self.invalidate_pack_cache(&record.app_id, &record.channel, &record.pack_id);
        crate::delivery::trace::record_op(
            "publish_pack",
            &record.app_id,
            &record.channel,
            started,
            false,
        );
        self.events.emit(DeliveryEvent::pack_published(
            record.app_id.clone(),
            record.channel.clone(),
            record.pack_id.clone(),
            record.version.clone(),
            record.build,
            &record.sha256,
            record.size_bytes,
            record.created_at_ms,
        ));
        Ok(record)
    }
}

/// 在 `AppCtx` 上获取 [`DeliveryHandle`] 的扩展 trait。
pub trait AppCtxDelivery {
    fn delivery(&self) -> Result<Arc<DeliveryHandle>, AppErr>;
}

impl AppCtxDelivery for AppCtx {
    fn delivery(&self) -> Result<Arc<DeliveryHandle>, AppErr> {
        self.require_state::<DeliveryHandle>()
    }
}

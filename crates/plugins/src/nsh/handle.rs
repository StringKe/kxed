use crate::delivery::{DeliveryHandle, DeliveryStore};
use crate::nsh::events::{NshEvent, NshEventEmitter, NshEventListener};
use crate::nsh::store::{wrap_delivery_store, NshStore, NshToDeliveryStoreAdapter};
use crate::nsh::{
    NewNshAppRelease, NewNshPackage, NshAppRelease, NshError, NshManifest, NshPackageRecord,
    NshRevocationList, NshSignedManifest, NshSigningKey,
};
use bytes::Bytes;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;
use std::time::Instant;

/// Native Shell 服务端运行期句柄，经 `ctx.nsh()?` 获取（底层委托 [`DeliveryHandle`]）。
#[derive(Clone)]
pub struct NshHandle {
    delivery: Arc<DeliveryHandle>,
    store: Arc<dyn NshStore>,
    prefix: String,
    events: NshEventEmitter,
}

impl NshHandle {
    pub fn new(
        store: Arc<dyn NshStore>,
        signing_key: Option<NshSigningKey>,
        prefix: impl Into<String>,
    ) -> Self {
        let prefix = prefix.into();
        let adapter: Arc<dyn DeliveryStore> = Arc::new(NshToDeliveryStoreAdapter(store.clone()));
        let delivery = Arc::new(DeliveryHandle::new(adapter, signing_key, prefix.clone()));
        Self {
            delivery,
            store,
            prefix,
            events: NshEventEmitter::new(),
        }
    }

    /// 从共享 [`DeliveryHandle`] 构造 NSH 薄门面句柄（指定 NSH 对外挂载前缀，如 `"/_nsh"`）。
    pub fn from_delivery(delivery: Arc<DeliveryHandle>) -> Self {
        let prefix = delivery.prefix().to_owned();
        Self::from_delivery_with_prefix(delivery, prefix)
    }

    /// 从共享 [`DeliveryHandle`] 与自定义 NSH 前缀构造薄门面句柄。
    pub fn from_delivery_with_prefix(
        delivery: Arc<DeliveryHandle>,
        prefix: impl Into<String>,
    ) -> Self {
        let store = wrap_delivery_store(delivery.store().clone());
        Self {
            delivery,
            store,
            prefix: prefix.into(),
            events: NshEventEmitter::new(),
        }
    }

    /// 绑定自定义脱敏事件发射器。
    #[must_use]
    pub fn with_event_emitter(mut self, emitter: NshEventEmitter) -> Self {
        self.events = emitter;
        self
    }

    /// 登记脱敏事件同步回调。
    pub fn on_event(&self, listener: NshEventListener) {
        self.events.add_listener(listener);
    }

    /// 订阅脱敏事件广播流。
    pub fn subscribe_events(&self) -> tokio::sync::broadcast::Receiver<NshEvent> {
        self.events.subscribe()
    }

    /// 返回底层通用 [`DeliveryHandle`] 引用。
    pub fn delivery(&self) -> &Arc<DeliveryHandle> {
        &self.delivery
    }

    /// 返回当前挂载的 HTTP 前缀（默认 `"/_nsh"`）。
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// 返回底层 NSH 存储接口引用。
    pub fn store(&self) -> &Arc<dyn NshStore> {
        &self.store
    }

    /// 返回当前已配置的 Ed25519 公钥（Base64，可写入 `nsh.json` 的 `updater.publicKey`）。
    pub fn public_key_base64(&self) -> Option<String> {
        self.delivery.public_key_base64()
    }

    /// 发布新的 `.nshpkg` 签名包：校验 `app_id`/`channel`/`file_name`、计算 SHA-256、强制 `build` 严格递增并存入同源资产。
    pub async fn publish_package(
        &self,
        input: NewNshPackage,
    ) -> Result<NshPackageRecord, NshError> {
        let started = Instant::now();
        if input.bytes.is_empty() {
            return Err(NshError::InvalidInput(
                "nshpkg payload must not be empty".to_owned(),
            ));
        }
        let record = self
            .delivery
            .publish_bundle(input.into())
            .await
            .map(NshPackageRecord::from)
            .map_err(NshError::from)?;
        crate::nsh::trace::record_op(
            "publish_package",
            &record.app_id,
            &record.channel,
            started,
            false,
        );
        self.events.emit(NshEvent::package_published(
            record.app_id.clone(),
            record.channel.clone(),
            record.version.clone(),
            record.build,
            &record.sha256,
            record.created_at_ms,
        ));
        Ok(record)
    }

    /// 发布新的原生 App 整包版本（对应 `nsh package` + `nsh update-manifest`）。
    pub async fn publish_app_release(
        &self,
        input: NewNshAppRelease,
    ) -> Result<NshAppRelease, NshError> {
        let started = Instant::now();
        let release = self
            .delivery
            .publish_runtime_release(input.into())
            .await
            .map(NshAppRelease::from)
            .map_err(NshError::from)?;
        crate::nsh::trace::record_op(
            "publish_app_release",
            &release.app_id,
            &release.channel,
            started,
            false,
        );
        self.events.emit(NshEvent::app_release_published(
            release.app_id.clone(),
            release.channel.clone(),
            release.version.clone(),
            release.build,
            release.created_at_ms,
        ));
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
        let started = Instant::now();
        let digest = self
            .delivery
            .upload_asset(app_id, channel, file_name, Bytes::from(bytes))
            .await
            .map_err(NshError::from)?;
        crate::nsh::trace::record_op("upload_asset", app_id, channel, started, false);
        self.events.emit(NshEvent::asset_uploaded(
            app_id,
            channel,
            &digest,
            kxed_utils::time::now_unix_ms_i64(),
        ));
        Ok(digest)
    }

    /// 读取同源资产字节。
    pub async fn get_asset(
        &self,
        app_id: &str,
        channel: &str,
        file_name: &str,
    ) -> Result<Option<Vec<u8>>, NshError> {
        self.delivery
            .get_asset(app_id, channel, file_name)
            .await
            .map(|opt| opt.map(|b| b.to_vec()))
            .map_err(NshError::from)
    }

    /// 发布或更新吊销列表（`sequence` 严格单调递增，防止旧列表重放恢复已吊销包或密钥）。
    pub async fn publish_revocation_list(
        &self,
        list: NshRevocationList,
    ) -> Result<NshRevocationList, NshError> {
        let started = Instant::now();
        let saved = self
            .delivery
            .publish_revocation_list(list.into())
            .await
            .map(NshRevocationList::from)
            .map_err(NshError::from)?;
        let count = saved.revoked_keys.len() + saved.revoked_packages.len();
        crate::nsh::trace::record_op("publish_revocation", &saved.app_id, "-", started, false);
        self.events.emit(NshEvent::revocation_published(
            saved.app_id.clone(),
            saved.sequence,
            count,
            saved.updated_at_ms,
        ));
        Ok(saved)
    }

    /// 读取指定应用的最新吊销列表。
    pub async fn latest_revocation_list(
        &self,
        app_id: &str,
    ) -> Result<Option<NshRevocationList>, NshError> {
        self.delivery
            .latest_revocation_list(app_id)
            .await
            .map(|opt| opt.map(NshRevocationList::from))
            .map_err(NshError::from)
    }

    /// 读取指定应用与渠道最新且未被吊销的 `.nshpkg` 包。
    pub async fn latest_active_package(
        &self,
        app_id: &str,
        channel: &str,
    ) -> Result<Option<NshPackageRecord>, NshError> {
        self.delivery
            .latest_active_bundle(app_id, channel)
            .await
            .map(|opt| opt.map(NshPackageRecord::from))
            .map_err(NshError::from)
    }

    /// 组装并签名 `latest.json` 清单（自动合并当前渠道的 App 整包发布与最新未吊销 OTA `.nshpkg`）。
    pub async fn build_signed_manifest(
        &self,
        app_id: &str,
        channel: &str,
    ) -> Result<Option<NshSignedManifest>, NshError> {
        let started = Instant::now();
        let Some(signed) = self
            .delivery
            .build_signed_manifest(app_id, channel)
            .await
            .map_err(NshError::from)?
        else {
            return Ok(None);
        };
        let manifest = NshManifest::from(signed.manifest);
        crate::nsh::trace::record_op("build_manifest", app_id, channel, started, false);
        self.events.emit(NshEvent::manifest_built(
            app_id,
            channel,
            manifest.version.clone(),
            manifest.build,
            kxed_utils::time::now_unix_ms_i64(),
        ));
        Ok(Some(NshSignedManifest {
            manifest,
            json_bytes: signed.json_bytes.to_vec(),
            signature_base64: signed.signature_base64,
        }))
    }

    /// 读取指定渠道的某语言发行说明 Markdown（供 `notes.<locale>.md` 端点返回）。
    pub async fn localized_notes(
        &self,
        app_id: &str,
        channel: &str,
        locale: &str,
    ) -> Result<Option<String>, NshError> {
        self.delivery
            .localized_notes(app_id, channel, locale)
            .await
            .map_err(NshError::from)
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

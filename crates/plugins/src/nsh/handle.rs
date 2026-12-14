use crate::delivery::{DeliveryHandle, DeliveryStore};
use crate::nsh::store::{NshStore, NshStoreFuture, NshToDeliveryStoreAdapter};
use crate::nsh::{
    NewNshAppRelease, NewNshPackage, NshAppRelease, NshError, NshManifest, NshPackageRecord,
    NshRevocationList, NshSignedManifest, NshSigningKey,
};
use bytes::Bytes;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// Native Shell 服务端运行期句柄，经 `ctx.nsh()?` 获取（底层委托 [`DeliveryHandle`]）。
#[derive(Clone)]
pub struct NshHandle {
    delivery: Arc<DeliveryHandle>,
    store: Arc<dyn NshStore>,
    prefix: String,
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
        let store: Arc<dyn NshStore> =
            Arc::new(DeliveryToNshStoreAdapter(delivery.store().clone()));
        Self {
            delivery,
            store,
            prefix: prefix.into(),
        }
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
        if input.bytes.is_empty() {
            return Err(NshError::InvalidInput(
                "nshpkg payload must not be empty".to_owned(),
            ));
        }
        self.delivery
            .publish_bundle(input.into())
            .await
            .map(NshPackageRecord::from)
            .map_err(NshError::from)
    }

    /// 发布新的原生 App 整包版本（对应 `nsh package` + `nsh update-manifest`）。
    pub async fn publish_app_release(
        &self,
        input: NewNshAppRelease,
    ) -> Result<NshAppRelease, NshError> {
        self.delivery
            .publish_runtime_release(input.into())
            .await
            .map(NshAppRelease::from)
            .map_err(NshError::from)
    }

    /// 上传原生 App 归档或 zstd 差分补丁至同源资产目录，返回 SHA-256 十六进制摘要。
    pub async fn upload_asset(
        &self,
        app_id: &str,
        channel: &str,
        file_name: &str,
        bytes: Vec<u8>,
    ) -> Result<String, NshError> {
        self.delivery
            .upload_asset(app_id, channel, file_name, Bytes::from(bytes))
            .await
            .map_err(NshError::from)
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
        self.delivery
            .publish_revocation_list(list.into())
            .await
            .map(NshRevocationList::from)
            .map_err(NshError::from)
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
        let Some(signed) = self
            .delivery
            .build_signed_manifest(app_id, channel)
            .await
            .map_err(NshError::from)?
        else {
            return Ok(None);
        };
        Ok(Some(NshSignedManifest {
            manifest: NshManifest::from(signed.manifest),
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

struct DeliveryToNshStoreAdapter(Arc<dyn DeliveryStore>);

impl NshStore for DeliveryToNshStoreAdapter {
    fn put_package(&self, record: NshPackageRecord) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            self.0
                .put_bundle(record.into())
                .await
                .map_err(NshError::from)
        })
    }

    fn latest_package<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> NshStoreFuture<'a, Option<NshPackageRecord>> {
        Box::pin(async move {
            self.0
                .latest_bundle(app_id, channel)
                .await
                .map(|opt| opt.map(NshPackageRecord::from))
                .map_err(NshError::from)
        })
    }

    fn list_packages<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        limit: usize,
    ) -> NshStoreFuture<'a, Vec<NshPackageRecord>> {
        Box::pin(async move {
            self.0
                .list_bundles(app_id, channel, limit)
                .await
                .map(|rows| rows.into_iter().map(NshPackageRecord::from).collect())
                .map_err(NshError::from)
        })
    }

    fn put_app_release(&self, release: NshAppRelease) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            self.0
                .put_runtime_release(release.into())
                .await
                .map_err(NshError::from)
        })
    }

    fn latest_app_release<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
    ) -> NshStoreFuture<'a, Option<NshAppRelease>> {
        Box::pin(async move {
            self.0
                .latest_runtime_release(app_id, channel)
                .await
                .map(|opt| opt.map(NshAppRelease::from))
                .map_err(NshError::from)
        })
    }

    fn put_revocation_list(&self, list: NshRevocationList) -> NshStoreFuture<'_, ()> {
        Box::pin(async move {
            self.0
                .put_revocation_list(list.into())
                .await
                .map_err(NshError::from)
        })
    }

    fn latest_revocation_list<'a>(
        &'a self,
        app_id: &'a str,
    ) -> NshStoreFuture<'a, Option<NshRevocationList>> {
        Box::pin(async move {
            self.0
                .latest_revocation_list(app_id)
                .await
                .map(|opt| opt.map(NshRevocationList::from))
                .map_err(NshError::from)
        })
    }

    fn put_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
        bytes: Vec<u8>,
    ) -> NshStoreFuture<'a, ()> {
        Box::pin(async move {
            self.0
                .put_asset_blob(app_id, channel, file_name, Bytes::from(bytes))
                .await
                .map_err(NshError::from)
        })
    }

    fn get_asset_blob<'a>(
        &'a self,
        app_id: &'a str,
        channel: &'a str,
        file_name: &'a str,
    ) -> NshStoreFuture<'a, Option<Vec<u8>>> {
        Box::pin(async move {
            self.0
                .get_asset_blob(app_id, channel, file_name)
                .await
                .map(|opt| opt.map(|b| b.to_vec()))
                .map_err(NshError::from)
        })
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

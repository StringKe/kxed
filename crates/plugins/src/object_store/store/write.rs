//! 对象写入操作（含镜像同步、脱敏事件发射与调试 trace 记录）。

#[cfg(feature = "livecell-object-store")]
use super::map_store_error;
use super::{ObjectStoreClient, ObjectStoreError};
use crate::object_store::events::ObjectStoreOperation;
use object_store::path::Path;
use object_store::{
    Attribute, AttributeValue, Attributes, ObjectStoreExt, PutMode, PutOptions, PutPayload,
    PutResult,
};
use std::time::Instant;

impl ObjectStoreClient {
    /// 具名 disk 配了 `mirror_to` 时，主存储写成功后再写镜像，失败按 `mirror_policy` 处理，见 [`ObjectStoreMirrorPolicy`]；`delete`、`copy`、`rename`、`writer` 与 `writer_bounded` 同理。
    pub async fn put(
        &self,
        path: &Path,
        payload: impl Into<PutPayload>,
    ) -> Result<PutResult, ObjectStoreError> {
        let started = Instant::now();
        let payload = payload.into();
        let bytes = payload.content_length() as u64;
        let outcome = async {
            let written = self.bounded(self.store.put(path, payload.clone())).await?;
            self.mirror_put(path, payload, Attributes::new()).await?;
            Ok(written)
        }
        .await;
        self.observe_mutation(
            ObjectStoreOperation::Put,
            path,
            None,
            Some(bytes),
            started,
            outcome.as_ref().err(),
        );
        outcome
    }

    /// 写入对象并附带 HTTP 元数据头（`Content-Type`、`Cache-Control`），并按 disk 配置同步写入镜像。
    pub async fn put_with_headers(
        &self,
        path: &Path,
        payload: impl Into<PutPayload>,
        content_type: Option<&str>,
        cache_control: Option<&str>,
    ) -> Result<PutResult, ObjectStoreError> {
        let mut attributes = Attributes::new();
        if let Some(content_type) = content_type {
            attributes.insert(
                Attribute::ContentType,
                AttributeValue::from(content_type.to_owned()),
            );
        }
        if let Some(cache_control) = cache_control {
            attributes.insert(
                Attribute::CacheControl,
                AttributeValue::from(cache_control.to_owned()),
            );
        }
        self.put_with_attributes(path, payload.into(), attributes)
            .await
    }

    pub(super) async fn put_with_attributes(
        &self,
        path: &Path,
        payload: PutPayload,
        attributes: Attributes,
    ) -> Result<PutResult, ObjectStoreError> {
        let started = Instant::now();
        let bytes = payload.content_length() as u64;
        let options = PutOptions {
            attributes: attributes.clone(),
            ..Default::default()
        };
        let outcome = async {
            let written = self
                .bounded(self.store.put_opts(path, payload.clone(), options))
                .await?;
            self.mirror_put(path, payload, attributes).await?;
            Ok(written)
        }
        .await;
        self.observe_mutation(
            ObjectStoreOperation::Put,
            path,
            None,
            Some(bytes),
            started,
            outcome.as_ref().err(),
        );
        outcome
    }

    /// 仅当对象尚不存在时写入（`PutMode::Create`），并按 disk 配置同步写入镜像。
    pub async fn put_create(
        &self,
        path: &Path,
        payload: impl Into<PutPayload>,
    ) -> Result<PutResult, ObjectStoreError> {
        let started = Instant::now();
        let payload = payload.into();
        let bytes = payload.content_length() as u64;
        let options = PutOptions {
            mode: PutMode::Create,
            ..Default::default()
        };
        let outcome = async {
            let written = self
                .bounded_commit(self.store.put_opts(path, payload.clone(), options))
                .await?;
            self.mirror_put(path, payload, Attributes::new()).await?;
            Ok(written)
        }
        .await;
        self.observe_mutation(
            ObjectStoreOperation::Put,
            path,
            None,
            Some(bytes),
            started,
            outcome.as_ref().err(),
        );
        outcome
    }

    /// 由调用方自行施加超时并托管迟到落盘清理的 `PutMode::Create` 写入（含镜像同步）。
    #[cfg(feature = "livecell-object-store")]
    pub(crate) async fn put_create_unbounded(
        &self,
        path: &Path,
        payload: PutPayload,
    ) -> Result<PutResult, ObjectStoreError> {
        let started = Instant::now();
        let bytes = payload.content_length() as u64;
        let options = PutOptions {
            mode: PutMode::Create,
            ..Default::default()
        };
        let outcome = async {
            let written = self
                .store
                .put_opts(path, payload.clone(), options)
                .await
                .map_err(map_store_error)?;
            self.mirror_put(path, payload, Attributes::new()).await?;
            Ok(written)
        }
        .await;
        self.observe_mutation(
            ObjectStoreOperation::Put,
            path,
            None,
            Some(bytes),
            started,
            outcome.as_ref().err(),
        );
        outcome
    }
}

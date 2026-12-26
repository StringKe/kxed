use super::DeliveryHandle;
use crate::delivery::DeliveryError;
use crate::delivery::crypto::{
    sha256_hex, validate_app_id, validate_asset_file_name, validate_channel, validate_pack_id,
};
use bytes::Bytes;

impl DeliveryHandle {
    /// 上传原生底座归档或 zstd 差分补丁至同源资产目录，返回 SHA-256 十六进制摘要。
    pub async fn upload_asset(
        &self,
        app_id: &str,
        channel: &str,
        file_name: &str,
        bytes: impl Into<Bytes>,
    ) -> Result<String, DeliveryError> {
        let started = std::time::Instant::now();
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        validate_asset_file_name(file_name)?;
        let bytes = bytes.into();
        let size_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let digest = sha256_hex(&bytes);
        self.put_immutable_asset_blob(app_id, channel, file_name, bytes, &digest)
            .await?;
        crate::delivery::trace::record_op("upload_asset", app_id, channel, started, false);
        self.events
            .emit(crate::delivery::DeliveryEvent::asset_uploaded(
                app_id,
                channel,
                &digest,
                size_bytes,
                kxed_utils::time::now_unix_ms_i64(),
            ));
        Ok(digest)
    }

    /// 读取同源资产字节（`Bytes` 零拷贝句柄）。
    pub async fn get_asset(
        &self,
        app_id: &str,
        channel: &str,
        file_name: &str,
    ) -> Result<Option<Bytes>, DeliveryError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        validate_asset_file_name(file_name)?;
        self.store.get_asset_blob(app_id, channel, file_name).await
    }

    /// 读取同源资产字节及 SHA-256 摘要。
    pub async fn get_asset_with_sha256(
        &self,
        app_id: &str,
        channel: &str,
        file_name: &str,
    ) -> Result<Option<(Bytes, String)>, DeliveryError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        validate_asset_file_name(file_name)?;
        self.store
            .get_asset_blob_with_sha256(app_id, channel, file_name)
            .await
    }

    /// 上传指定分包的同源资产字节，返回 SHA-256 十六进制摘要。
    pub async fn upload_pack_asset(
        &self,
        app_id: &str,
        channel: &str,
        pack_id: &str,
        file_name: &str,
        bytes: impl Into<Bytes>,
    ) -> Result<String, DeliveryError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        validate_pack_id(pack_id)?;
        validate_asset_file_name(file_name)?;
        let bytes = bytes.into();
        let digest = sha256_hex(&bytes);
        self.put_immutable_pack_blob(app_id, channel, pack_id, file_name, bytes, &digest)
            .await?;
        Ok(digest)
    }

    pub(super) async fn put_immutable_asset_blob(
        &self,
        app_id: &str,
        channel: &str,
        file_name: &str,
        bytes: Bytes,
        attempted_sha256: &str,
    ) -> Result<(), DeliveryError> {
        if let Some((_, existing_sha256)) = self
            .store
            .get_asset_blob_with_sha256(app_id, channel, file_name)
            .await?
        {
            if existing_sha256 == attempted_sha256 {
                return Ok(());
            }
            return Err(DeliveryError::AssetConflict {
                app_id: app_id.to_owned(),
                channel: channel.to_owned(),
                file_name: file_name.to_owned(),
                existing_sha256,
                attempted_sha256: attempted_sha256.to_owned(),
            });
        }
        self.store
            .put_asset_blob(app_id, channel, file_name, bytes)
            .await
    }

    pub(super) async fn put_immutable_pack_blob(
        &self,
        app_id: &str,
        channel: &str,
        pack_id: &str,
        file_name: &str,
        bytes: Bytes,
        attempted_sha256: &str,
    ) -> Result<(), DeliveryError> {
        if let Some((_, existing_sha256)) = self
            .store
            .get_pack_blob_with_sha256(app_id, channel, pack_id, file_name)
            .await?
        {
            if existing_sha256 == attempted_sha256 {
                return Ok(());
            }
            return Err(DeliveryError::AssetConflict {
                app_id: app_id.to_owned(),
                channel: format!("{channel}/packs/{pack_id}"),
                file_name: file_name.to_owned(),
                existing_sha256,
                attempted_sha256: attempted_sha256.to_owned(),
            });
        }
        self.store
            .put_pack_blob(app_id, channel, pack_id, file_name, bytes)
            .await
    }

    /// 读取分包资产字节及 SHA-256 摘要。
    pub async fn get_pack_asset_with_sha256(
        &self,
        app_id: &str,
        channel: &str,
        pack_id: &str,
        file_name: &str,
    ) -> Result<Option<(Bytes, String)>, DeliveryError> {
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        validate_pack_id(pack_id)?;
        validate_asset_file_name(file_name)?;
        self.store
            .get_pack_blob_with_sha256(app_id, channel, pack_id, file_name)
            .await
    }

    /// 发布或更新吊销列表（`sequence` 严格单调递增，防止旧列表重放恢复已吊销包、分包或密钥）。
    pub async fn publish_revocation_list(
        &self,
        list: crate::delivery::RevocationList,
    ) -> Result<crate::delivery::RevocationList, DeliveryError> {
        let started = std::time::Instant::now();
        validate_app_id(&list.app_id)?;
        self.store.put_revocation_list(list.clone()).await?;
        self.invalidate_app_caches(&list.app_id);
        let count =
            list.revoked_keys.len() + list.revoked_packages.len() + list.revoked_packs.len();
        crate::delivery::trace::record_op("publish_revocation", &list.app_id, "-", started, false);
        self.events
            .emit(crate::delivery::DeliveryEvent::revocation_published(
                list.app_id.clone(),
                list.sequence,
                count,
                list.updated_at_ms,
            ));
        Ok(list)
    }

    /// 读取指定应用的最新吊销列表。
    pub async fn latest_revocation_list(
        &self,
        app_id: &str,
    ) -> Result<Option<crate::delivery::RevocationList>, DeliveryError> {
        validate_app_id(app_id)?;
        self.store.latest_revocation_list(app_id).await
    }
}

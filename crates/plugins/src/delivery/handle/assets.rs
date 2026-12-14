use super::DeliveryHandle;
use crate::delivery::crypto::{
    sha256_hex, validate_app_id, validate_asset_file_name, validate_channel, validate_pack_id,
};
use crate::delivery::DeliveryError;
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
        validate_app_id(app_id)?;
        validate_channel(channel)?;
        validate_asset_file_name(file_name)?;
        let bytes = bytes.into();
        let digest = sha256_hex(&bytes);
        self.store
            .put_asset_blob(app_id, channel, file_name, bytes)
            .await?;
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
        self.store
            .put_pack_blob(app_id, channel, pack_id, file_name, bytes)
            .await?;
        Ok(digest)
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
}

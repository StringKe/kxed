use bytes::Bytes;

use crate::delivery::{DeliveryError, SparkleAppcastOptions};

use super::DeliveryHandle;

impl DeliveryHandle {
    /// 构建指定应用与渠道的 Sparkle `appcast-mac.xml` 字节载荷；无 macOS 资产时返回 `None`。
    pub async fn build_sparkle_appcast_xml(
        &self,
        app_id: &str,
        channel: &str,
        options: &SparkleAppcastOptions,
    ) -> Result<Option<Bytes>, DeliveryError> {
        let Some(signed) = self.build_signed_manifest(app_id, channel).await? else {
            return Ok(None);
        };
        Ok(signed
            .manifest
            .to_sparkle_appcast_xml(options)
            .map(Bytes::from))
    }
}

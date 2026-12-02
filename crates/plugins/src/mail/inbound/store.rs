use crate::mail::address::validate_header_text;
use crate::mail::inbound::{InboundAttachment, InboundInlineAsset, InboundMail};
use crate::mail::MailError;
use crate::object_store::{ObjectPath, ObjectStoreClient, ObjectStoreError};
use bytes::Bytes;

impl InboundAttachment {
    /// 将附件内容写入对象存储，返回写入的对象键。
    #[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
    pub async fn save_to_object_store(
        &self,
        store: &ObjectStoreClient,
        key: impl AsRef<str>,
    ) -> Result<String, MailError> {
        save_bytes_to_object_store(store, key.as_ref(), self.data.clone()).await
    }
}

impl InboundInlineAsset {
    /// 将内联资源写入对象存储，返回写入的对象键。
    #[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
    pub async fn save_to_object_store(
        &self,
        store: &ObjectStoreClient,
        key: impl AsRef<str>,
    ) -> Result<String, MailError> {
        save_bytes_to_object_store(store, key.as_ref(), self.data.clone()).await
    }
}

impl InboundMail {
    /// 将全部普通附件依次写入对象存储的 `<key_prefix>/<index>-<filename>` 路径，返回写入的对象键列表。
    #[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
    pub async fn save_attachments_to_object_store(
        &self,
        store: &ObjectStoreClient,
        key_prefix: &str,
    ) -> Result<Vec<String>, MailError> {
        let prefix = key_prefix.trim().trim_end_matches('/');
        validate_header_text("attachment key_prefix", prefix)?;
        if prefix.is_empty() {
            return Err(MailError::invalid_request(
                "attachment key_prefix must not be empty",
            ));
        }
        let mut keys = Vec::with_capacity(self.attachments.len());
        for (index, attachment) in self.attachments.iter().enumerate() {
            let safe_name = sanitize_filename(attachment.filename.as_deref(), index);
            let key = format!("{prefix}/{index}-{safe_name}");
            let saved = attachment.save_to_object_store(store, key).await?;
            keys.push(saved);
        }
        Ok(keys)
    }
}

fn sanitize_filename(filename: Option<&str>, index: usize) -> String {
    let raw = filename.unwrap_or("").trim();
    let cleaned: String = raw
        .chars()
        .filter(|ch| !matches!(ch, '/' | '\\' | '\0' | '\r' | '\n'))
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        format!("attachment-{index}.bin")
    } else {
        cleaned
    }
}

async fn save_bytes_to_object_store(
    store: &ObjectStoreClient,
    key: &str,
    data: Bytes,
) -> Result<String, MailError> {
    validate_header_text("attachment key", key)?;
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err(MailError::invalid_request(
            "object-store attachment key must not be empty",
        ));
    }
    let path = ObjectPath::from(trimmed);
    store
        .put(&path, data)
        .await
        .map_err(map_store_write_error)?;
    Ok(trimmed.to_owned())
}

fn map_store_write_error(error: ObjectStoreError) -> MailError {
    if error.is_unavailable() {
        MailError::AttachmentUnavailable {
            reason: error.to_string(),
        }
    } else {
        MailError::AttachmentFailed {
            reason: error.to_string(),
        }
    }
}
